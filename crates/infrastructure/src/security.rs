//! Primitives cryptographiques agiles de production (`Argon2id` versionné, JWT `HS256` avec `kid`
//! et rotation de trousseau, refresh tokens 256 bits, chiffrement symétrique `AES-256-GCM` versionné)
//! et horloge système.
//!
//! ## Agilité cryptographique (`docs/adr/0006-agilite-cryptographique-et-post-quantique.md`)
//! - **Mots de passe** : format versionné `v1:<profil>:$argon2id$v=19$m=...,t=...,p=...$...`
//!   (rétrocompatible en lecture avec les hashes PHC bruts `$argon2id$...` existants).
//!   Les paramètres OWASP par défaut sont `Argon2id` v19, `m = 19 456 KiB` (19 MiB), `t = 2`,
//!   `p = 1`, sel CSPRNG 16 octets (`OsRng`), sortie 32 octets, effacement `zeroize`.
//! - **JWT Access Tokens** : `HS256` (`HMAC-SHA256`, secret ≥ 256 bits) — résistant aux attaques
//!   quantiques (insensible à Shor, ≥ 128 bits contre Grover, TTL 15 min) — avec en-tête explicite
//!   `alg = "HS256"` et `kid` permettant la rotation sans coupure via trousseau multi-clés.
//! - **Chiffrement de données** : enveloppe auto-descriptive versionnée `v1:aes-256-gcm` avec
//!   `kid` et authentification de l'en-tête dans l'AAD.

use aes_gcm::aead::{Aead, Generate, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier, SaltString};
use argon2::{Algorithm as ArgonAlgorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm as JwtAlgorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use sunustock_application::{
    AccessTokenClaims, AppError, Clock, DataCipher, IssuedAccessToken, IssuedRefreshToken,
    PasswordHasher, TokenService, VersionedCiphertext,
};
use sunustock_domain::{Role, UserId};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

/// Préfixe de versionnement des hashes de mots de passe.
pub const PASSWORD_HASH_VERSION_PREFIX: &str = "v1:";

/// Identifiant de profil Argon2id OWASP par défaut (`m=19456 KiB, t=2, p=1`).
pub const DEFAULT_ARGON2_PROFILE_ID: &str = "argon2id-owasp2024";

/// Identifiant complet versionné du profil Argon2id par défaut.
pub const DEFAULT_PASSWORD_ALGORITHM_ID: &str = "v1:argon2id-owasp2024";

/// Identifiant de clé JWT par défaut lorsqu'un secret unique est configuré.
pub const DEFAULT_JWT_KID: &str = "k1";

/// Identifiant canonique de la suite symétrique `AES-256-GCM` versionnée.
pub const AES256_GCM_ALGORITHM_ID: &str = "v1:aes-256-gcm";

/// Horloge système UTC de production.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Implémentation agile `Argon2id` du port `PasswordHasher` avec identifiant d'algorithme versionné
/// et détection automatique de migration (`needs_rehash`).
#[derive(Clone)]
pub struct Argon2PasswordHasher {
    algorithm_id: &'static str,
    profile_name: &'static str,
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

    /// Instancie le hasher avec le profil OWASP par défaut (`v1:argon2id-owasp2024`).
    #[must_use]
    pub fn owasp_default() -> Self {
        Self {
            algorithm_id: DEFAULT_PASSWORD_ALGORITHM_ID,
            profile_name: DEFAULT_ARGON2_PROFILE_ID,
            memory_kib: Self::OWASP_MEMORY_KIB,
            iterations: Self::OWASP_ITERATIONS,
            parallelism: Self::OWASP_PARALLELISM,
            dummy_hash: format!(
                "{PASSWORD_HASH_VERSION_PREFIX}{DEFAULT_ARGON2_PROFILE_ID}:{}",
                Self::DUMMY_PHC_HASH
            ),
        }
    }

    /// Instancie un profil `Argon2id` personnalisé (ex. durcissement futur `v1:argon2id-owasp2026`
    /// ou test de migration transparente des paramètres au login).
    pub fn with_profile(
        algorithm_id: &'static str,
        memory_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> Result<Self, AppError> {
        let profile_name = algorithm_id
            .strip_prefix(PASSWORD_HASH_VERSION_PREFIX)
            .filter(|p| !p.is_empty() && !p.contains(':'))
            .ok_or_else(|| {
                AppError::Internal(format!(
                    "identifiant d'algorithme mot de passe invalide '{algorithm_id}' (attendu 'v1:<profil>')"
                ))
            })?;
        // Valide immédiatement les paramètres Argon2id
        let _ = Params::new(memory_kib, iterations, parallelism, Some(32))
            .map_err(|err| AppError::Internal(format!("paramètres Argon2 invalides: {err}")))?;

        Ok(Self {
            algorithm_id,
            profile_name,
            memory_kib,
            iterations,
            parallelism,
            dummy_hash: format!("{algorithm_id}:{}", Self::DUMMY_PHC_HASH),
        })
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

    /// Sépare l'éventuel préfixe versionné `v1:<profil>:` de la chaîne PHC sous-jacente.
    fn split_versioned_hash(stored: &str) -> (Option<&str>, &str) {
        if let Some(rest) = stored.strip_prefix(PASSWORD_HASH_VERSION_PREFIX)
            && let Some((profile, phc)) = rest.split_once(':')
            && phc.starts_with('$')
        {
            return (Some(profile), phc);
        }
        (None, stored)
    }
}

impl Default for Argon2PasswordHasher {
    fn default() -> Self {
        Self::owasp_default()
    }
}

impl PasswordHasher for Argon2PasswordHasher {
    fn active_algorithm_id(&self) -> &'static str {
        self.algorithm_id
    }

    fn identify_algorithm<'a>(&self, password_hash: &'a str) -> &'a str {
        if let Some(rest) = password_hash.strip_prefix(PASSWORD_HASH_VERSION_PREFIX)
            && let Some((profile, phc)) = rest.split_once(':')
            && phc.starts_with('$')
        {
            // Retourne le slice complet `v1:<profil>` sans allocation
            let prefix_len = PASSWORD_HASH_VERSION_PREFIX.len() + profile.len();
            return &password_hash[..prefix_len];
        }
        if password_hash.starts_with("$argon2id$") {
            return "legacy:argon2id-phc";
        }
        "unknown"
    }

    fn needs_rehash(&self, password_hash: &str) -> bool {
        let (profile, phc_str) = Self::split_versioned_hash(password_hash);
        if profile != Some(self.profile_name) {
            return true;
        }
        let Ok(parsed) = PasswordHash::new(phc_str) else {
            return true;
        };
        if parsed.algorithm.as_str() != "argon2id" || parsed.version != Some(19) {
            return true;
        }
        let m_ok = parsed
            .params
            .get_decimal("m")
            .is_some_and(|v| v == self.memory_kib);
        let t_ok = parsed
            .params
            .get_decimal("t")
            .is_some_and(|v| v == self.iterations);
        let p_ok = parsed
            .params
            .get_decimal("p")
            .is_some_and(|v| v == self.parallelism);
        !(m_ok && t_ok && p_ok)
    }

    fn hash(&self, password: &str) -> Result<String, AppError> {
        let argon2 = self.build_argon2()?;
        let salt = SaltString::generate(&mut OsRng);
        let mut secret_bytes = password.as_bytes().to_vec();
        let phc = argon2
            .hash_password(&secret_bytes, &salt)
            .map(|h| h.to_string())
            .map_err(|err| AppError::Internal(format!("échec hachage Argon2id: {err}")));
        secret_bytes.zeroize();
        phc.map(|raw_phc| format!("{}:{raw_phc}", self.algorithm_id))
    }

    fn verify(&self, password: &str, password_hash: &str) -> Result<bool, AppError> {
        let (_, phc_str) = Self::split_versioned_hash(password_hash);
        let parsed = PasswordHash::new(phc_str)
            .map_err(|err| AppError::Internal(format!("hash PHC invalide en base: {err}")))?;
        // Argon2::default() lit les paramètres exacts (m, t, p, version) depuis la chaîne PHC stockée,
        // ce qui permet de vérifier un ancien hash avant de le migrer vers le nouveau profil.
        let verifier = Argon2::default();
        let mut secret_bytes = password.as_bytes().to_vec();
        let valid = verifier.verify_password(&secret_bytes, &parsed).is_ok();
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

#[derive(Clone)]
struct HmacKeyMaterial {
    encoding: EncodingKey,
    decoding: DecodingKey,
}

/// Service JWT `HS256` avec gestion de trousseau multi-clés (`kid`) pour rotation sans coupure,
/// et génération de refresh tokens opaques 256 bits (`OsRng` + digest `SHA-256`).
#[derive(Clone)]
pub struct JwtTokenService {
    active_kid: String,
    keys: HashMap<String, HmacKeyMaterial>,
    access_ttl_seconds: u64,
    refresh_ttl_seconds: u64,
}

impl JwtTokenService {
    /// Longueur minimale imposée à chaque secret HMAC (32 octets / 256 bits).
    pub const MIN_SECRET_BYTES: usize = 32;

    /// Crée le service JWT à clé unique (`kid = "k1"`) en refusant tout secret < 256 bits.
    pub fn new(
        secret: &str,
        access_ttl_seconds: u64,
        refresh_ttl_seconds: u64,
    ) -> Result<Self, AppError> {
        Self::with_keyring(
            DEFAULT_JWT_KID,
            [(DEFAULT_JWT_KID.to_owned(), secret.to_owned())],
            access_ttl_seconds,
            refresh_ttl_seconds,
        )
    }

    /// Crée le service JWT avec un trousseau de clés `(kid, secret)` pour la rotation sans coupure.
    ///
    /// - `active_kid` signe tous les nouveaux jetons (header `alg = "HS256"`, `kid = active_kid`).
    /// - Toutes les clés présentes dans `keyring` sont acceptées en vérification selon le `kid` du jeton.
    pub fn with_keyring<I>(
        active_kid: impl Into<String>,
        keyring: I,
        access_ttl_seconds: u64,
        refresh_ttl_seconds: u64,
    ) -> Result<Self, AppError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        if access_ttl_seconds == 0 || refresh_ttl_seconds == 0 {
            return Err(AppError::Internal(
                "les durées de vie JWT/refresh doivent être > 0".to_owned(),
            ));
        }

        let active_kid = active_kid.into();
        if active_kid.trim().is_empty() {
            return Err(AppError::Internal(
                "JWT_ACTIVE_KID ne peut pas être vide".to_owned(),
            ));
        }

        let mut keys = HashMap::new();
        for (kid, secret) in keyring {
            if kid.trim().is_empty() {
                return Err(AppError::Internal("kid JWT vide interdit".to_owned()));
            }
            if secret.len() < Self::MIN_SECRET_BYTES {
                return Err(AppError::Internal(format!(
                    "secret JWT trop court pour kid '{kid}' (minimum {} octets / 256 bits)",
                    Self::MIN_SECRET_BYTES
                )));
            }
            let bytes = secret.as_bytes();
            let material = HmacKeyMaterial {
                encoding: EncodingKey::from_secret(bytes),
                decoding: DecodingKey::from_secret(bytes),
            };
            if keys.insert(kid.clone(), material).is_some() {
                return Err(AppError::Internal(format!(
                    "kid JWT '{kid}' dupliqué dans le trousseau"
                )));
            }
        }

        if !keys.contains_key(&active_kid) {
            return Err(AppError::Internal(format!(
                "la clé active '{active_kid}' est absente du trousseau JWT"
            )));
        }

        Ok(Self {
            active_kid,
            keys,
            access_ttl_seconds,
            refresh_ttl_seconds,
        })
    }

    /// Retourne l'identifiant de la clé active (`kid`).
    #[must_use]
    pub fn active_kid(&self) -> &str {
        &self.active_kid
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

        let active_key = self
            .keys
            .get(&self.active_kid)
            .ok_or_else(|| AppError::Internal("clé active JWT introuvable".to_owned()))?;

        // Algorithme fixé explicitement à HS256 + kid de rotation (jamais "none")
        let mut header = Header::new(JwtAlgorithm::HS256);
        header.kid = Some(self.active_kid.clone());

        let token = jsonwebtoken::encode(&header, &claims, &active_key.encoding)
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
        let header = jsonwebtoken::decode_header(token).map_err(|_| AppError::InvalidToken)?;
        if header.alg != JwtAlgorithm::HS256 {
            return Err(AppError::InvalidToken);
        }
        let kid = header.kid.as_deref().ok_or(AppError::InvalidToken)?;
        let key_material = self.keys.get(kid).ok_or(AppError::InvalidToken)?;

        // Validation stricte : seul HS256 est accepté (rejette alg=none, RS256, etc.)
        let mut validation = Validation::new(JwtAlgorithm::HS256);
        validation.validate_exp = false; // Validé explicitement contre `now` (horloge injectable)
        validation.required_spec_claims.insert("sub".to_owned());
        validation.required_spec_claims.insert("exp".to_owned());

        let data =
            jsonwebtoken::decode::<JwtClaimsWire>(token, &key_material.decoding, &validation)
                .map_err(|_| AppError::InvalidToken)?;

        if data.header.alg != JwtAlgorithm::HS256 || data.claims.exp <= now.timestamp() {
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
        generate_opaque_refresh_token(now, self.refresh_ttl_seconds)
    }

    fn hash_refresh_token(&self, raw_token: &str) -> String {
        hash_opaque_refresh_token(raw_token)
    }
}

/// Génère un refresh token opaque 256 bits (`OsRng`) et son empreinte `SHA-256`.
pub(crate) fn generate_opaque_refresh_token(
    now: DateTime<Utc>,
    refresh_ttl_seconds: u64,
) -> IssuedRefreshToken {
    let mut random_bytes = [0_u8; 32]; // 256 bits CSPRNG
    OsRng.fill_bytes(&mut random_bytes);
    let raw_token = URL_SAFE_NO_PAD.encode(random_bytes);
    random_bytes.zeroize();

    let token_hash = hash_opaque_refresh_token(&raw_token);
    let ttl = i64::try_from(refresh_ttl_seconds).unwrap_or(604_800);
    let expires_at = now + Duration::seconds(ttl);

    IssuedRefreshToken {
        raw_token,
        token_hash,
        expires_at,
    }
}

/// Calcule le digest `SHA-256` hexadécimal (64 car.) d'un refresh token opaque.
#[must_use]
pub(crate) fn hash_opaque_refresh_token(raw_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// Chiffreur symétrique agile `AES-256-GCM` avec enveloppe versionnée (`v1:aes-256-gcm`)
/// et trousseau multi-clés (`kid`) pour rotation de clés de chiffrement de données au repos.
#[derive(Clone)]
pub struct Aes256GcmDataCipher {
    active_kid: String,
    keys: HashMap<String, Zeroizing<[u8; 32]>>,
}

impl Aes256GcmDataCipher {
    /// Construit le chiffreur avec un trousseau de clés 256 bits `(kid, key_32_bytes)`.
    pub fn with_keyring<I>(active_kid: impl Into<String>, keyring: I) -> Result<Self, AppError>
    where
        I: IntoIterator<Item = (String, [u8; 32])>,
    {
        let active_kid = active_kid.into();
        if active_kid.trim().is_empty() {
            return Err(AppError::Internal(
                "kid actif AES-256-GCM vide interdit".to_owned(),
            ));
        }

        let mut keys = HashMap::new();
        for (kid, key_bytes) in keyring {
            if kid.trim().is_empty() {
                return Err(AppError::Internal(
                    "kid AES-256-GCM vide interdit".to_owned(),
                ));
            }
            if keys
                .insert(kid.clone(), Zeroizing::new(key_bytes))
                .is_some()
            {
                return Err(AppError::Internal(format!(
                    "kid AES-256-GCM '{kid}' dupliqué"
                )));
            }
        }
        if !keys.contains_key(&active_kid) {
            return Err(AppError::Internal(format!(
                "clé active AES-256-GCM '{active_kid}' absente du trousseau"
            )));
        }
        Ok(Self { active_kid, keys })
    }
}

/// Construit un AAD composite liant cryptographiquement les métadonnées d'enveloppe à `user_aad`.
pub(crate) fn build_composite_aad(
    version: u8,
    algorithm: &str,
    key_id: &str,
    kem_header: Option<&str>,
    user_aad: &[u8],
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(
        1 + algorithm.len() + key_id.len() + kem_header.map_or(0, str::len) + user_aad.len() + 16,
    );
    buf.push(version);
    for field in [
        algorithm.as_bytes(),
        key_id.as_bytes(),
        kem_header.unwrap_or("").as_bytes(),
        user_aad,
    ] {
        let len = u32::try_from(field.len()).unwrap_or(u32::MAX);
        buf.extend_from_slice(&len.to_be_bytes());
        buf.extend_from_slice(field);
    }
    buf
}

impl DataCipher for Aes256GcmDataCipher {
    fn algorithm_id(&self) -> &'static str {
        AES256_GCM_ALGORITHM_ID
    }

    fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> Result<VersionedCiphertext, AppError> {
        let key_bytes = self
            .keys
            .get(&self.active_kid)
            .ok_or_else(|| AppError::Internal("clé active AES-256-GCM introuvable".to_owned()))?;
        let key = Key::<Aes256Gcm>::from(*(*key_bytes));
        let cipher = Aes256Gcm::new(&key);
        let nonce = Nonce::generate();
        let composite_aad =
            build_composite_aad(1, AES256_GCM_ALGORITHM_ID, &self.active_kid, None, aad);

        let ciphertext = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &composite_aad,
                },
            )
            .map_err(|_| AppError::Internal("échec chiffrement AES-256-GCM".to_owned()))?;

        Ok(VersionedCiphertext {
            version: 1,
            algorithm: AES256_GCM_ALGORITHM_ID.to_owned(),
            key_id: self.active_kid.clone(),
            kem_header: None,
            nonce_b64: URL_SAFE_NO_PAD.encode(nonce.as_slice()),
            ciphertext_b64: URL_SAFE_NO_PAD.encode(ciphertext),
        })
    }

    fn decrypt(&self, envelope: &VersionedCiphertext, aad: &[u8]) -> Result<Vec<u8>, AppError> {
        if envelope.version != 1 || envelope.algorithm != AES256_GCM_ALGORITHM_ID {
            return Err(AppError::Validation {
                field: "algorithm",
                message: format!(
                    "enveloppe chiffrée incompatible (version={}, alg='{}')",
                    envelope.version, envelope.algorithm
                ),
            });
        }
        let key_bytes = self
            .keys
            .get(&envelope.key_id)
            .ok_or(AppError::InvalidToken)?;

        let nonce_vec = URL_SAFE_NO_PAD
            .decode(&envelope.nonce_b64)
            .map_err(|_| AppError::InvalidToken)?;
        let nonce_arr: [u8; 12] = nonce_vec.try_into().map_err(|_| AppError::InvalidToken)?;
        let nonce = Nonce::from(nonce_arr);

        let ciphertext = URL_SAFE_NO_PAD
            .decode(&envelope.ciphertext_b64)
            .map_err(|_| AppError::InvalidToken)?;

        let composite_aad = build_composite_aad(
            envelope.version,
            &envelope.algorithm,
            &envelope.key_id,
            envelope.kem_header.as_deref(),
            aad,
        );
        let key = Key::<Aes256Gcm>::from(*(*key_bytes));
        let cipher = Aes256Gcm::new(&key);
        cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &ciphertext,
                    aad: &composite_aad,
                },
            )
            .map_err(|_| AppError::InvalidToken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn argon2id_hashes_verifies_and_detects_rehash_across_profiles() -> Result<(), AppError> {
        let hasher_v1 = Argon2PasswordHasher::owasp_default();
        let hash = hasher_v1.hash("AdminSunuStock#2026")?;
        assert!(hash.starts_with("v1:argon2id-owasp2024:$argon2id$v=19$m=19456,t=2,p=1$"));
        assert_eq!(hasher_v1.identify_algorithm(&hash), "v1:argon2id-owasp2024");
        assert!(!hasher_v1.needs_rehash(&hash));
        assert!(hasher_v1.verify("AdminSunuStock#2026", &hash)?);
        assert!(!hasher_v1.verify("WrongPassword#2026", &hash)?);
        hasher_v1.verify_dummy("SomeUnknownEmailPassword");

        // Un ancien hash PHC nu (sans préfixe v1:...) est vérifié ET marqué à migrer
        let legacy_phc = Argon2PasswordHasher::DUMMY_PHC_HASH;
        assert_eq!(
            hasher_v1.identify_algorithm(legacy_phc),
            "legacy:argon2id-phc"
        );
        assert!(hasher_v1.needs_rehash(legacy_phc));

        // Changement de paramètres (ex. profil durci v1:argon2id-hardened) détecte le ré-hachage
        let hasher_hardened =
            Argon2PasswordHasher::with_profile("v1:argon2id-hardened", 24_576, 3, 1)?;
        assert!(hasher_hardened.needs_rehash(&hash));
        // Et reste capable de vérifier l'ancien hash avant migration !
        assert!(hasher_hardened.verify("AdminSunuStock#2026", &hash)?);

        let migrated = hasher_hardened.hash("AdminSunuStock#2026")?;
        assert!(migrated.starts_with("v1:argon2id-hardened:$argon2id$v=19$m=24576,t=3,p=1$"));
        assert!(!hasher_hardened.needs_rehash(&migrated));
        assert!(hasher_hardened.verify("AdminSunuStock#2026", &migrated)?);
        Ok(())
    }

    #[test]
    fn jwt_enforces_kid_and_supports_zero_downtime_key_rotation() -> Result<(), AppError> {
        assert!(JwtTokenService::new("too-short", 900, 604_800).is_err());

        let secret_k1 = "sunustock-key-1-secret-at-least-32-bytes-long-alpha";
        let secret_k2 = "sunustock-key-2-secret-at-least-32-bytes-long-bravo";

        let now = Utc
            .with_ymd_and_hms(2026, 12, 6, 15, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let uid = UserId::new();

        // Phase 1 : émission sous k1
        let svc_k1 = JwtTokenService::with_keyring(
            "k1",
            [("k1".to_owned(), secret_k1.to_owned())],
            900,
            604_800,
        )?;
        let tok_k1 = svc_k1.issue_access_token(uid, Role::Admin, now)?;
        let hdr_k1 = jsonwebtoken::decode_header(&tok_k1.token)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(hdr_k1.alg, JwtAlgorithm::HS256);
        assert_eq!(hdr_k1.kid.as_deref(), Some("k1"));

        // Phase 2 : rotation vers k2 tout en conservant k1 en vérification
        let svc_rot = JwtTokenService::with_keyring(
            "k2",
            [
                ("k2".to_owned(), secret_k2.to_owned()),
                ("k1".to_owned(), secret_k1.to_owned()),
            ],
            900,
            604_800,
        )?;
        let tok_k2 = svc_rot.issue_access_token(uid, Role::StockManager, now)?;
        let hdr_k2 = jsonwebtoken::decode_header(&tok_k2.token)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(hdr_k2.kid.as_deref(), Some("k2"));

        // Les jetons k1 et k2 sont tous deux valides pendant la fenêtre de recouvrement
        assert_eq!(svc_rot.verify_access_token(&tok_k1.token, now)?.sub, uid);
        assert_eq!(
            svc_rot.verify_access_token(&tok_k2.token, now)?.role,
            Role::StockManager
        );

        // Phase 3 : retrait de k1 -> k1 immédiatement rejeté, k2 toujours valide
        let svc_k2_only = JwtTokenService::with_keyring(
            "k2",
            [("k2".to_owned(), secret_k2.to_owned())],
            900,
            604_800,
        )?;
        assert_eq!(
            svc_k2_only.verify_access_token(&tok_k1.token, now),
            Err(AppError::InvalidToken)
        );
        assert_eq!(
            svc_k2_only.verify_access_token(&tok_k2.token, now)?.sub,
            uid
        );

        // Jeton expiré, alg=none ou sans kid -> refusés
        assert_eq!(
            svc_k2_only.verify_access_token(&tok_k2.token, now + Duration::seconds(900)),
            Err(AppError::InvalidToken)
        );
        let header_no_kid = Header::new(JwtAlgorithm::HS256);
        let tok_no_kid = jsonwebtoken::encode(
            &header_no_kid,
            &JwtClaimsWire {
                sub: uid.as_uuid(),
                role: Role::Admin,
                exp: now.timestamp() + 900,
                iat: now.timestamp(),
                jti: Uuid::now_v7(),
            },
            &EncodingKey::from_secret(secret_k2.as_bytes()),
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(
            svc_k2_only.verify_access_token(&tok_no_kid, now),
            Err(AppError::InvalidToken)
        );

        // Refresh token 256 bits -> 43 car. base64url + hash SHA-256 64 car. hex
        let r1 = svc_k2_only.generate_refresh_token(now);
        let r2 = svc_k2_only.generate_refresh_token(now);
        assert_ne!(r1.raw_token, r2.raw_token);
        assert_eq!(r1.raw_token.len(), 43);
        assert_eq!(r1.token_hash.len(), 64);
        assert_eq!(svc_k2_only.hash_refresh_token(&r1.raw_token), r1.token_hash);
        Ok(())
    }

    #[test]
    fn aes256_gcm_versioned_cipher_supports_rotation_and_tamper_detection() -> Result<(), AppError>
    {
        let k1 = [0x11_u8; 32];
        let k2 = [0x22_u8; 32];
        let cipher_v1 = Aes256GcmDataCipher::with_keyring("dek-1", [("dek-1".to_owned(), k1)])?;
        let env = cipher_v1.encrypt(b"export-comptable-ziguinchor", b"tenant:sunustock")?;
        assert_eq!(env.version, 1);
        assert_eq!(env.algorithm, AES256_GCM_ALGORITHM_ID);
        assert_eq!(env.key_id, "dek-1");

        // Rotation vers dek-2 tout en déchiffrant dek-1
        let cipher_rot = Aes256GcmDataCipher::with_keyring(
            "dek-2",
            [("dek-2".to_owned(), k2), ("dek-1".to_owned(), k1)],
        )?;
        let pt = cipher_rot.decrypt(&env, b"tenant:sunustock")?;
        assert_eq!(pt, b"export-comptable-ziguinchor");

        // Altération AAD ou key_id -> échec d'authentification
        assert_eq!(
            cipher_rot.decrypt(&env, b"tenant:autre"),
            Err(AppError::InvalidToken)
        );
        let mut tampered_kid = env;
        tampered_kid.key_id = "dek-2".to_owned();
        assert_eq!(
            cipher_rot.decrypt(&tampered_kid, b"tenant:sunustock"),
            Err(AppError::InvalidToken)
        );
        Ok(())
    }
}
