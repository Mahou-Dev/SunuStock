//! Primitives cryptographiques (`Argon2id`, JWT `HS256`, refresh tokens 256 bits) et horloge système.
//!
//! Paramètres Argon2id recommandés OWASP ASVS / Password Storage Cheat Sheet :
//! - Variante : `Argon2id` version `0x13` (v19)
//! - Mémoire (`m_cost`) : `19 456 KiB` (19 MiB)
//! - Itérations (`t_cost`) : `2`
//! - Parallélisme (`p_cost`) : `1`
//! - Longueur du hash : `32` octets, sel CSPRNG : `16` octets.

use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier, SaltString};
use argon2::{Algorithm as ArgonAlgorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm as JwtAlgorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sunustock_application::{
    AccessTokenClaims, AppError, Clock, IssuedAccessToken, IssuedRefreshToken, PasswordHasher,
    TokenService,
};
use sunustock_domain::{Role, UserId};
use uuid::Uuid;
use zeroize::Zeroize;

/// Horloge système UTC de production.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Implémentation `Argon2id` du port `PasswordHasher`.
#[derive(Clone)]
pub struct Argon2PasswordHasher {
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    dummy_hash: String,
}

impl Argon2PasswordHasher {
    /// Paramètres OWASP par défaut (`m=19456 KiB`, `t=2`, `p=1`).
    pub const OWASP_MEMORY_KIB: u32 = 19_456;
    /// Nombre d'itérations OWASP par défaut.
    pub const OWASP_ITERATIONS: u32 = 2;
    /// Parallélisme OWASP par défaut.
    pub const OWASP_PARALLELISM: u32 = 1;

    /// Hash factice valide pré-calculé aux paramètres OWASP pour égaliser le temps de réponse.
    const DUMMY_PHC_HASH: &'static str = "$argon2id$v=19$m=19456,t=2,p=1$7XPHVDPOdkNJAcZyTjdUHQ$gh/sLFZgRaOXrcBFGquwEaNmpeDSQPXFQcj1A8lD6PY";

    /// Instancie le hasher avec les paramètres OWASP recommandés.
    #[must_use]
    pub fn owasp_default() -> Self {
        Self {
            memory_kib: Self::OWASP_MEMORY_KIB,
            iterations: Self::OWASP_ITERATIONS,
            parallelism: Self::OWASP_PARALLELISM,
            dummy_hash: Self::DUMMY_PHC_HASH.to_owned(),
        }
    }

    fn build_argon2(&self) -> Result<Argon2<'static>, AppError> {
        let params = Params::new(self.memory_kib, self.iterations, self.parallelism, Some(32))
            .map_err(|err| AppError::Internal(format!("paramètres Argon2 invalides: {err}")))?;
        Ok(Argon2::new(
            ArgonAlgorithm::Argon2id,
            Version::V0x13,
            params,
        ))
    }
}

impl Default for Argon2PasswordHasher {
    fn default() -> Self {
        Self::owasp_default()
    }
}

impl PasswordHasher for Argon2PasswordHasher {
    fn hash(&self, password: &str) -> Result<String, AppError> {
        let argon2 = self.build_argon2()?;
        let salt = SaltString::generate(&mut OsRng);
        let mut secret_bytes = password.as_bytes().to_vec();
        let result = argon2
            .hash_password(&secret_bytes, &salt)
            .map(|h| h.to_string())
            .map_err(|err| AppError::Internal(format!("échec hachage Argon2id: {err}")));
        secret_bytes.zeroize();
        result
    }

    fn verify(&self, password: &str, password_hash: &str) -> Result<bool, AppError> {
        let parsed = PasswordHash::new(password_hash)
            .map_err(|err| AppError::Internal(format!("hash PHC invalide en base: {err}")))?;
        let argon2 = self.build_argon2()?;
        let mut secret_bytes = password.as_bytes().to_vec();
        let valid = argon2.verify_password(&secret_bytes, &parsed).is_ok();
        secret_bytes.zeroize();
        Ok(valid)
    }

    fn verify_dummy(&self, password: &str) {
        let _ = self.verify(password, &self.dummy_hash);
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct JwtClaimsWire {
    sub: Uuid,
    role: Role,
    exp: i64,
    iat: i64,
    jti: Uuid,
}

/// Service JWT (`HS256` figé) + génération de refresh tokens opaques 256 bits.
#[derive(Clone)]
pub struct JwtTokenService {
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
    access_ttl_seconds: u64,
    refresh_ttl_seconds: u64,
}

impl JwtTokenService {
    /// Longueur minimale imposée au secret HMAC (32 octets / 256 bits).
    pub const MIN_SECRET_BYTES: usize = 32;

    /// Crée le service JWT en refusant tout secret trop court.
    pub fn new(
        secret: &str,
        access_ttl_seconds: u64,
        refresh_ttl_seconds: u64,
    ) -> Result<Self, AppError> {
        if secret.len() < Self::MIN_SECRET_BYTES {
            return Err(AppError::Internal(format!(
                "JWT_SECRET trop court (minimum {} octets)",
                Self::MIN_SECRET_BYTES
            )));
        }
        if access_ttl_seconds == 0 || refresh_ttl_seconds == 0 {
            return Err(AppError::Internal(
                "les durées de vie JWT/refresh doivent être > 0".to_owned(),
            ));
        }
        let secret_bytes = secret.as_bytes();
        Ok(Self {
            encoding_key: EncodingKey::from_secret(secret_bytes),
            decoding_key: DecodingKey::from_secret(secret_bytes),
            access_ttl_seconds,
            refresh_ttl_seconds,
        })
    }
}

impl TokenService for JwtTokenService {
    fn issue_access_token(
        &self,
        user_id: UserId,
        role: Role,
        now: DateTime<Utc>,
    ) -> Result<IssuedAccessToken, AppError> {
        let ttl_i64 = i64::try_from(self.access_ttl_seconds)
            .map_err(|_| AppError::Internal("TTL access token hors bornes".to_owned()))?;
        let iat = now.timestamp();
        let exp = iat
            .checked_add(ttl_i64)
            .ok_or_else(|| AppError::Internal("overflow exp JWT".to_owned()))?;
        let jti = Uuid::now_v7();

        let claims = JwtClaimsWire {
            sub: user_id.as_uuid(),
            role,
            exp,
            iat,
            jti,
        };

        // Algorithme fixé explicitement à HS256 (jamais "none")
        let header = Header::new(JwtAlgorithm::HS256);
        let token = jsonwebtoken::encode(&header, &claims, &self.encoding_key)
            .map_err(|err| AppError::Internal(format!("échec signature JWT: {err}")))?;

        Ok(IssuedAccessToken {
            token,
            expires_in_seconds: self.access_ttl_seconds,
            jti,
        })
    }

    fn verify_access_token(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<AccessTokenClaims, AppError> {
        // Validation stricte : seul HS256 est accepté (rejette alg=none, RS256, etc.)
        let mut validation = Validation::new(JwtAlgorithm::HS256);
        validation.validate_exp = false; // Validé explicitement contre `now` (horloge injectable)
        validation.required_spec_claims.insert("sub".to_owned());
        validation.required_spec_claims.insert("exp".to_owned());

        let data = jsonwebtoken::decode::<JwtClaimsWire>(token, &self.decoding_key, &validation)
            .map_err(|_| AppError::InvalidToken)?;

        if data.header.alg != JwtAlgorithm::HS256 {
            return Err(AppError::InvalidToken);
        }

        if data.claims.exp <= now.timestamp() {
            return Err(AppError::InvalidToken);
        }

        Ok(AccessTokenClaims {
            sub: UserId::from_uuid(data.claims.sub),
            role: data.claims.role,
            exp: data.claims.exp,
            iat: data.claims.iat,
            jti: data.claims.jti,
        })
    }

    fn generate_refresh_token(&self, now: DateTime<Utc>) -> IssuedRefreshToken {
        let mut random_bytes = [0_u8; 32]; // 256 bits CSPRNG
        OsRng.fill_bytes(&mut random_bytes);
        let raw_token = URL_SAFE_NO_PAD.encode(random_bytes);
        random_bytes.zeroize();

        let token_hash = self.hash_refresh_token(&raw_token);
        let ttl = i64::try_from(self.refresh_ttl_seconds).unwrap_or(604_800);
        let expires_at = now + Duration::seconds(ttl);

        IssuedRefreshToken {
            raw_token,
            token_hash,
            expires_at,
        }
    }

    fn hash_refresh_token(&self, raw_token: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(raw_token.as_bytes());
        hex::encode(hasher.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn argon2id_hashes_and_verifies_passwords() -> Result<(), AppError> {
        let hasher = Argon2PasswordHasher::owasp_default();
        let hash = hasher.hash("AdminSunuStock#2026")?;
        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(hasher.verify("AdminSunuStock#2026", &hash)?);
        assert!(!hasher.verify("WrongPassword#2026", &hash)?);
        hasher.verify_dummy("SomeUnknownEmailPassword");
        Ok(())
    }

    #[test]
    fn jwt_rejects_short_secret_alg_none_tampering_and_expiry() -> Result<(), AppError> {
        assert!(JwtTokenService::new("too-short", 900, 604_800).is_err());

        let svc = JwtTokenService::new(
            "sunustock-secret-key-with-at-least-32-characters",
            900,
            604_800,
        )?;
        let now = Utc
            .with_ymd_and_hms(2026, 12, 3, 15, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let uid = UserId::new();

        let issued = svc.issue_access_token(uid, Role::Admin, now)?;
        let claims = svc.verify_access_token(&issued.token, now + Duration::seconds(60))?;
        assert_eq!(claims.sub, uid);
        assert_eq!(claims.role, Role::Admin);
        assert_eq!(claims.jti, issued.jti);

        // Expiré à +900s exact
        assert_eq!(
            svc.verify_access_token(&issued.token, now + Duration::seconds(900)),
            Err(AppError::InvalidToken)
        );

        // Jeton alg=none forgé refusé
        let header_none = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(format!(
            r#"{{"sub":"{}","role":"admin","exp":{},"iat":{},"jti":"{}"}}"#,
            uid.as_uuid(),
            now.timestamp() + 900,
            now.timestamp(),
            Uuid::now_v7()
        ));
        let forged_none = format!("{header_none}.{payload}.");
        assert_eq!(
            svc.verify_access_token(&forged_none, now),
            Err(AppError::InvalidToken)
        );

        // Refresh token 256 bits -> 43 car. base64url + hash SHA-256 64 car. hex
        let r1 = svc.generate_refresh_token(now);
        let r2 = svc.generate_refresh_token(now);
        assert_ne!(r1.raw_token, r2.raw_token);
        assert_eq!(r1.raw_token.len(), 43);
        assert_eq!(r1.token_hash.len(), 64);
        assert_eq!(svc.hash_refresh_token(&r1.raw_token), r1.token_hash);
        Ok(())
    }
}
