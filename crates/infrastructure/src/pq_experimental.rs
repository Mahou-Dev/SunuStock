//! Module **post-quantique expérimental** (activé uniquement par la feature Cargo `pq-experimental`).
//!
//! > **AVERTISSEMENT DE SÉCURITÉ — NE PAS UTILISER EN PRODUCTION** :
//! > 1. Les crates RustCrypto `ml-dsa = "=0.1.2"` et `ml-kem = "=0.3.4"` implémentent les standards
//! >    finalisés NIST FIPS 204 / FIPS 203, mais sont encore en version `0.x` **sans audit
//! >    cryptographique indépendant complet**.
//! > 2. Une signature `ML-DSA-65` pèse **3 309 octets** (jeton JWT compact ~4,6 Ko contre ~250 o en `HS256`),
//! >    ce qui dépasse les limites usuelles de certains cookies HTTP (4 Ko) et dégrade la bande passante mobile.
//! > 3. La spécification IETF JOSE/JWT pour `ML-DSA` est encore en cours d'adoption dans l'écosystème.
//! >
//! > Ce module sert à **prouver concrètement l'agilité de l'architecture hexagonale** (substitution du
//! > port `TokenService` et du port `DataCipher` sans modifier ni `sunustock-domain` ni `sunustock-application`),
//! > à mesurer taille/latence et à prototyper le chiffrement hybride des sauvegardes sensibles.

use crate::security::{
    build_composite_aad, generate_opaque_refresh_token, hash_opaque_refresh_token,
};
use aes_gcm::aead::{Aead, Generate as AeadGenerate, KeyInit as AeadKeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key as AesKey, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use hkdf::Hkdf;
use ml_dsa::{Keypair, MlDsa65, Signature, Signer, SigningKey, Verifier, VerifyingKey};
use ml_kem::kem::{Decapsulate, Encapsulate, Kem};
use ml_kem::{Ciphertext, DecapsulationKey, EncapsulationKey, MlKem768};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;
use sunustock_application::{
    AccessTokenClaims, AppError, DataCipher, IssuedAccessToken, IssuedRefreshToken, TokenService,
    VersionedCiphertext,
};
use sunustock_domain::{Role, UserId};
use uuid::Uuid;
use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// Algorithme inscrit dans l'en-tête JWS expérimental `ML-DSA-65` (FIPS 204).
pub const ML_DSA_65_JWS_ALG: &str = "ML-DSA-65";

/// Taille exacte en octets d'une signature `ML-DSA-65` (FIPS 204).
pub const ML_DSA_65_SIGNATURE_BYTES: usize = 3_309;

/// Identifiant canonique de la suite hybride expérimentale de chiffrement d'archives/exports.
pub const HYBRID_PQ_BACKUP_ALG_ID: &str = "v1:x25519-mlkem768-hkdf-sha256-aes256gcm";

const HYBRID_KEM_SALT: &[u8] = b"SunuStock-Hybrid-KEM-X25519-MLKEM768-v1";

// =============================================================================
// 1. Adaptateur expérimental `TokenService` en ML-DSA-65 (FIPS 204)
// =============================================================================

#[derive(Debug, Serialize, Deserialize)]
struct MlDsaJwtHeader {
    alg: String,
    typ: String,
    kid: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct MlDsaJwtClaims {
    sub: Uuid,
    role: Role,
    exp: i64,
    iat: i64,
    jti: Uuid,
}

/// Second adaptateur **EXPÉRIMENTAL** du port hexagonal `TokenService` signant les jetons d'accès
/// avec **ML-DSA-65** (`ml-dsa = "=0.1.2"`, NIST FIPS 204).
///
/// **NON recommandé en production** (crate non auditée, signatures de 3 309 octets).
#[derive(Clone)]
pub struct MlDsa65TokenService {
    active_kid: String,
    signing_key: SigningKey<MlDsa65>,
    verifying_keys: HashMap<String, VerifyingKey<MlDsa65>>,
    access_ttl_seconds: u64,
    refresh_ttl_seconds: u64,
}

impl MlDsa65TokenService {
    /// Génère une nouvelle paire éphémère `ML-DSA-65` sous `active_kid` (pour prototypage/tests).
    pub fn generate_ephemeral(
        active_kid: impl Into<String>,
        access_ttl_seconds: u64,
        refresh_ttl_seconds: u64,
    ) -> Result<Self, AppError> {
        if access_ttl_seconds == 0 || refresh_ttl_seconds == 0 {
            return Err(AppError::Internal(
                "les durées de vie JWT/refresh doivent être > 0".to_owned(),
            ));
        }
        let active_kid = active_kid.into();
        if active_kid.trim().is_empty() {
            return Err(AppError::Internal("kid ML-DSA-65 vide interdit".to_owned()));
        }

        let signing_key = SigningKey::<MlDsa65>::generate();
        let verifying_key = signing_key.verifying_key().clone();
        let mut verifying_keys = HashMap::new();
        verifying_keys.insert(active_kid.clone(), verifying_key);

        Ok(Self {
            active_kid,
            signing_key,
            verifying_keys,
            access_ttl_seconds,
            refresh_ttl_seconds,
        })
    }

    /// Ajoute une clé publique de vérification précédente dans le trousseau (rotation `kid`).
    pub fn register_verifying_key(
        &mut self,
        kid: impl Into<String>,
        verifying_key: VerifyingKey<MlDsa65>,
    ) {
        self.verifying_keys.insert(kid.into(), verifying_key);
    }

    /// Retourne la clé publique `ML-DSA-65` correspondant à la clé de signature active.
    #[must_use]
    pub fn active_verifying_key(&self) -> VerifyingKey<MlDsa65> {
        self.signing_key.verifying_key().clone()
    }

    /// Retourne le `kid` actif.
    #[must_use]
    pub fn active_kid(&self) -> &str {
        &self.active_kid
    }
}

impl TokenService for MlDsa65TokenService {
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

        let header = MlDsaJwtHeader {
            alg: ML_DSA_65_JWS_ALG.to_owned(),
            typ: "JWT".to_owned(),
            kid: self.active_kid.clone(),
        };
        let claims = MlDsaJwtClaims {
            sub: user_id.as_uuid(),
            role,
            exp,
            iat,
            jti,
        };

        let header_json = serde_json::to_vec(&header)
            .map_err(|err| AppError::Internal(format!("sérialisation header ML-DSA: {err}")))?;
        let claims_json = serde_json::to_vec(&claims)
            .map_err(|err| AppError::Internal(format!("sérialisation claims ML-DSA: {err}")))?;

        let signing_input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header_json),
            URL_SAFE_NO_PAD.encode(claims_json)
        );

        let signature: Signature<MlDsa65> = self.signing_key.sign(signing_input.as_bytes());
        let encoded_sig = signature.encode();
        let sig_b64 = URL_SAFE_NO_PAD.encode(encoded_sig.as_slice());

        Ok(IssuedAccessToken {
            token: format!("{signing_input}.{sig_b64}"),
            expires_in_seconds: self.access_ttl_seconds,
            jti,
        })
    }

    fn verify_access_token(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<AccessTokenClaims, AppError> {
        let mut parts = token.split('.');
        let (Some(hdr_b64), Some(claims_b64), Some(sig_b64), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(AppError::InvalidToken);
        };

        let hdr_bytes = URL_SAFE_NO_PAD
            .decode(hdr_b64)
            .map_err(|_| AppError::InvalidToken)?;
        let header: MlDsaJwtHeader =
            serde_json::from_slice(&hdr_bytes).map_err(|_| AppError::InvalidToken)?;
        if header.alg != ML_DSA_65_JWS_ALG || header.typ != "JWT" {
            return Err(AppError::InvalidToken);
        }

        let verifying_key = self
            .verifying_keys
            .get(&header.kid)
            .ok_or(AppError::InvalidToken)?;

        let sig_bytes = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .map_err(|_| AppError::InvalidToken)?;
        let signature = Signature::<MlDsa65>::try_from(sig_bytes.as_slice())
            .map_err(|_| AppError::InvalidToken)?;

        let signing_input = format!("{hdr_b64}.{claims_b64}");
        verifying_key
            .verify(signing_input.as_bytes(), &signature)
            .map_err(|_| AppError::InvalidToken)?;

        let claims_bytes = URL_SAFE_NO_PAD
            .decode(claims_b64)
            .map_err(|_| AppError::InvalidToken)?;
        let claims: MlDsaJwtClaims =
            serde_json::from_slice(&claims_bytes).map_err(|_| AppError::InvalidToken)?;

        if claims.exp <= now.timestamp() {
            return Err(AppError::InvalidToken);
        }

        Ok(AccessTokenClaims {
            sub: UserId::from_uuid(claims.sub),
            role: claims.role,
            exp: claims.exp,
            iat: claims.iat,
            jti: claims.jti,
        })
    }

    fn generate_refresh_token(&self, now: DateTime<Utc>) -> IssuedRefreshToken {
        generate_opaque_refresh_token(now, self.refresh_ttl_seconds)
    }

    fn hash_refresh_token(&self, raw_token: &str) -> String {
        hash_opaque_refresh_token(raw_token)
    }
}

// =============================================================================
// 2. Chiffrement hybride expérimental d'exports / sauvegardes
//    (X25519 + ML-KEM-768 + HKDF-SHA256 + AES-256-GCM)
// =============================================================================

#[derive(Debug, Serialize, Deserialize)]
struct HybridKemHeader {
    x25519_epk_b64: String,
    mlkem768_ct_b64: String,
}

/// Paire de clés hybride **EXPÉRIMENTALE** (`X25519` + `ML-KEM-768` FIPS 203) pour le chiffrement
/// d'exports sensibles (PDF/XLSX) ou de sauvegardes PostgreSQL.
pub struct HybridPqKeypair {
    key_id: String,
    x25519_secret: StaticSecret,
    x25519_public: X25519PublicKey,
    mlkem_dk: DecapsulationKey<MlKem768>,
    mlkem_ek: EncapsulationKey<MlKem768>,
}

impl HybridPqKeypair {
    /// Génère une nouvelle paire hybride fraîche (`X25519` + `ML-KEM-768`).
    pub fn generate(key_id: impl Into<String>) -> Result<Self, AppError> {
        let key_id = key_id.into();
        if key_id.trim().is_empty() {
            return Err(AppError::Internal(
                "key_id de la paire hybride vide interdit".to_owned(),
            ));
        }
        let x25519_secret = StaticSecret::random();
        let x25519_public = X25519PublicKey::from(&x25519_secret);
        let (decapsulation_key, encapsulation_key) = MlKem768::generate_keypair();
        Ok(Self {
            key_id,
            x25519_secret,
            x25519_public,
            mlkem_dk: decapsulation_key,
            mlkem_ek: encapsulation_key,
        })
    }

    /// Retourne l'identifiant de clé (`kid`).
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.key_id
    }
}

/// Adaptateur **EXPÉRIMENTAL** du port `DataCipher` combinant `X25519` + `ML-KEM-768` +
/// `HKDF-SHA256` + `AES-256-GCM`.
///
/// La sécurité de la clé de données (`DEK` 256 bits) tient tant qu'au moins **l'un** des deux
/// schémas (`X25519` ou `ML-KEM-768`) demeure invaincu.
pub struct HybridPqBackupCipher {
    keypair: HybridPqKeypair,
}

impl HybridPqBackupCipher {
    /// Instancie le chiffreur hybride autour d'une paire `HybridPqKeypair`.
    #[must_use]
    pub const fn new(keypair: HybridPqKeypair) -> Self {
        Self { keypair }
    }

    fn derive_hybrid_dek(
        ss_mlkem: &[u8],
        ss_x25519: &[u8],
        ct_mlkem: &[u8],
        epk_x25519: &[u8],
        recipient_pk_x25519: &[u8],
        key_id: &str,
    ) -> Result<Zeroizing<[u8; 32]>, AppError> {
        // Combiner hybride avec liaison explicite des ciphertexts et clés publiques (type X-Wing / IETF)
        let mut ikm = Zeroizing::new(Vec::with_capacity(
            ss_mlkem.len()
                + ss_x25519.len()
                + ct_mlkem.len()
                + epk_x25519.len()
                + recipient_pk_x25519.len(),
        ));
        ikm.extend_from_slice(ss_mlkem);
        ikm.extend_from_slice(ss_x25519);
        ikm.extend_from_slice(ct_mlkem);
        ikm.extend_from_slice(epk_x25519);
        ikm.extend_from_slice(recipient_pk_x25519);

        let hk = Hkdf::<Sha256>::new(Some(HYBRID_KEM_SALT), &ikm);
        let mut info = Vec::with_capacity(HYBRID_PQ_BACKUP_ALG_ID.len() + 1 + key_id.len());
        info.extend_from_slice(HYBRID_PQ_BACKUP_ALG_ID.as_bytes());
        info.push(b':');
        info.extend_from_slice(key_id.as_bytes());

        let mut dek = Zeroizing::new([0_u8; 32]);
        hk.expand(&info, &mut *dek)
            .map_err(|_| AppError::Internal("échec dérivation HKDF-SHA256 hybride".to_owned()))?;
        Ok(dek)
    }
}

impl DataCipher for HybridPqBackupCipher {
    fn algorithm_id(&self) -> &'static str {
        HYBRID_PQ_BACKUP_ALG_ID
    }

    fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> Result<VersionedCiphertext, AppError> {
        // 1. Encapsulation ML-KEM-768 (FIPS 203)
        let (ct_mlkem, ss_mlkem) = self.keypair.mlkem_ek.encapsulate();

        // 2. Accord de clé éphémère X25519
        let eph_secret = EphemeralSecret::random();
        let eph_public = X25519PublicKey::from(&eph_secret);
        let ss_x25519 = eph_secret.diffie_hellman(&self.keypair.x25519_public);

        // 3. Combiner HKDF-SHA256 -> DEK AES-256
        let dek = Self::derive_hybrid_dek(
            ss_mlkem.as_slice(),
            ss_x25519.as_bytes(),
            ct_mlkem.as_slice(),
            eph_public.as_bytes(),
            self.keypair.x25519_public.as_bytes(),
            &self.keypair.key_id,
        )?;

        let kem_header_obj = HybridKemHeader {
            x25519_epk_b64: URL_SAFE_NO_PAD.encode(eph_public.as_bytes()),
            mlkem768_ct_b64: URL_SAFE_NO_PAD.encode(ct_mlkem.as_slice()),
        };
        let kem_header_json = serde_json::to_vec(&kem_header_obj)
            .map_err(|err| AppError::Internal(format!("encodage kem_header: {err}")))?;
        let kem_header_b64 = URL_SAFE_NO_PAD.encode(kem_header_json);

        // 4. Chiffrement authentifié AES-256-GCM liant le kem_header + métadonnées dans l'AAD
        let key = AesKey::<Aes256Gcm>::from(*dek);
        let cipher = Aes256Gcm::new(&key);
        let nonce = Nonce::generate();
        let composite_aad = build_composite_aad(
            1,
            HYBRID_PQ_BACKUP_ALG_ID,
            &self.keypair.key_id,
            Some(&kem_header_b64),
            aad,
        );

        let ciphertext = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &composite_aad,
                },
            )
            .map_err(|_| AppError::Internal("échec chiffrement hybride AES-256-GCM".to_owned()))?;

        Ok(VersionedCiphertext {
            version: 1,
            algorithm: HYBRID_PQ_BACKUP_ALG_ID.to_owned(),
            key_id: self.keypair.key_id.clone(),
            kem_header: Some(kem_header_b64),
            nonce_b64: URL_SAFE_NO_PAD.encode(nonce.as_slice()),
            ciphertext_b64: URL_SAFE_NO_PAD.encode(ciphertext),
        })
    }

    fn decrypt(&self, envelope: &VersionedCiphertext, aad: &[u8]) -> Result<Vec<u8>, AppError> {
        if envelope.version != 1 || envelope.algorithm != HYBRID_PQ_BACKUP_ALG_ID {
            return Err(AppError::Validation {
                field: "algorithm",
                message: format!(
                    "enveloppe hybride incompatible (version={}, alg='{}')",
                    envelope.version, envelope.algorithm
                ),
            });
        }
        if envelope.key_id != self.keypair.key_id {
            return Err(AppError::InvalidToken);
        }

        let kem_header_b64 = envelope
            .kem_header
            .as_deref()
            .ok_or(AppError::InvalidToken)?;
        let kem_header_bytes = URL_SAFE_NO_PAD
            .decode(kem_header_b64)
            .map_err(|_| AppError::InvalidToken)?;
        let kem_header: HybridKemHeader =
            serde_json::from_slice(&kem_header_bytes).map_err(|_| AppError::InvalidToken)?;

        let epk_bytes: [u8; 32] = URL_SAFE_NO_PAD
            .decode(&kem_header.x25519_epk_b64)
            .map_err(|_| AppError::InvalidToken)?
            .try_into()
            .map_err(|_| AppError::InvalidToken)?;
        let epk_x25519 = X25519PublicKey::from(epk_bytes);

        let ct_mlkem_bytes = URL_SAFE_NO_PAD
            .decode(&kem_header.mlkem768_ct_b64)
            .map_err(|_| AppError::InvalidToken)?;
        let ct_mlkem = Ciphertext::<MlKem768>::try_from(ct_mlkem_bytes.as_slice())
            .map_err(|_| AppError::InvalidToken)?;

        // Décapsulation ML-KEM-768 (rejet implicite FIPS 203 si ct altéré -> DEK invalide -> échec tag GCM)
        let ss_mlkem = self.keypair.mlkem_dk.decapsulate(&ct_mlkem);
        let ss_x25519 = self.keypair.x25519_secret.diffie_hellman(&epk_x25519);

        let dek = Self::derive_hybrid_dek(
            ss_mlkem.as_slice(),
            ss_x25519.as_bytes(),
            ct_mlkem.as_slice(),
            epk_x25519.as_bytes(),
            self.keypair.x25519_public.as_bytes(),
            &self.keypair.key_id,
        )?;

        let nonce_arr: [u8; 12] = URL_SAFE_NO_PAD
            .decode(&envelope.nonce_b64)
            .map_err(|_| AppError::InvalidToken)?
            .try_into()
            .map_err(|_| AppError::InvalidToken)?;
        let nonce = Nonce::from(nonce_arr);
        let ciphertext = URL_SAFE_NO_PAD
            .decode(&envelope.ciphertext_b64)
            .map_err(|_| AppError::InvalidToken)?;

        let composite_aad = build_composite_aad(
            envelope.version,
            &envelope.algorithm,
            &envelope.key_id,
            Some(kem_header_b64),
            aad,
        );
        let key = AesKey::<Aes256Gcm>::from(*dek);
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
    use crate::security::JwtTokenService;
    use chrono::{Duration, TimeZone};
    use std::time::Instant;

    #[test]
    fn ml_dsa_65_signs_verifies_rotates_and_measures_size_and_latency() -> Result<(), AppError> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 6, 17, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let uid = UserId::new();

        let svc_k1 = MlDsa65TokenService::generate_ephemeral("pq-k1", 900, 604_800)?;
        let start_sign = Instant::now();
        let issued = svc_k1.issue_access_token(uid, Role::Admin, now)?;
        let sign_elapsed = start_sign.elapsed();

        let start_verify = Instant::now();
        let claims = svc_k1.verify_access_token(&issued.token, now + Duration::seconds(10))?;
        let verify_elapsed = start_verify.elapsed();

        assert_eq!(claims.sub, uid);
        assert_eq!(claims.role, Role::Admin);
        assert_eq!(claims.jti, issued.jti);

        // Comparaison de taille réelle ML-DSA-65 vs HS256
        let hs256_svc = JwtTokenService::new(
            "sunustock-benchmark-secret-key-at-least-32-bytes",
            900,
            604_800,
        )?;
        let hs256_tok = hs256_svc.issue_access_token(uid, Role::Admin, now)?;

        let sig_b64 = issued.token.split('.').nth(2).unwrap_or("");
        let sig_raw = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(sig_raw.len(), ML_DSA_65_SIGNATURE_BYTES);
        assert!(issued.token.len() > 4_400);

        println!(
            "[PQ-BENCH] ML-DSA-65 token={} bytes (sig={} bytes) | HS256 token={} bytes | sign={:?} | verify={:?}",
            issued.token.len(),
            sig_raw.len(),
            hs256_tok.token.len(),
            sign_elapsed,
            verify_elapsed
        );

        // Falsification du payload ou expiration -> rejet
        let mut tampered = issued.token.clone();
        tampered.replace_range(0..1, if tampered.starts_with('A') { "B" } else { "A" });
        assert_eq!(
            svc_k1.verify_access_token(&tampered, now),
            Err(AppError::InvalidToken)
        );
        assert_eq!(
            svc_k1.verify_access_token(&issued.token, now + Duration::seconds(900)),
            Err(AppError::InvalidToken)
        );

        // Rotation kid pq-k1 -> pq-k2
        let mut svc_k2 = MlDsa65TokenService::generate_ephemeral("pq-k2", 900, 604_800)?;
        svc_k2.register_verifying_key("pq-k1", svc_k1.active_verifying_key());
        assert_eq!(svc_k2.verify_access_token(&issued.token, now)?.sub, uid);
        Ok(())
    }

    #[test]
    fn hybrid_x25519_mlkem768_aes256gcm_roundtrip_and_tamper_resistance() -> Result<(), AppError> {
        let kp = HybridPqKeypair::generate("backup-pq-2026")?;
        let cipher = HybridPqBackupCipher::new(kp);

        let export_csv =
            b"sku,name,cump_centimes,stock_millis\nSUNU-01-001,Ciment 50kg,410000,45000\n";
        let aad = b"export:stock-valuation:2026-12-06";

        let envelope = cipher.encrypt(export_csv, aad)?;
        assert_eq!(envelope.version, 1);
        assert_eq!(envelope.algorithm, HYBRID_PQ_BACKUP_ALG_ID);
        assert_eq!(envelope.key_id, "backup-pq-2026");
        assert!(envelope.kem_header.is_some());

        let decrypted = cipher.decrypt(&envelope, aad)?;
        assert_eq!(decrypted, export_csv);

        // AAD altérée -> rejet
        assert_eq!(
            cipher.decrypt(&envelope, b"export:autre"),
            Err(AppError::InvalidToken)
        );

        // 1 bit altéré dans le ciphertext -> rejet
        let mut bad_ct = envelope.clone();
        let mut raw_ct = URL_SAFE_NO_PAD
            .decode(&bad_ct.ciphertext_b64)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        raw_ct[0] ^= 0x01;
        bad_ct.ciphertext_b64 = URL_SAFE_NO_PAD.encode(raw_ct);
        assert_eq!(cipher.decrypt(&bad_ct, aad), Err(AppError::InvalidToken));

        // Mauvaise clé privée destinataire -> rejet
        let other_cipher = HybridPqBackupCipher::new(HybridPqKeypair::generate("backup-pq-2026")?);
        assert_eq!(
            other_cipher.decrypt(&envelope, aad),
            Err(AppError::InvalidToken)
        );
        Ok(())
    }
}
