//! Tests d'intégration d'agilité cryptographique et de préparation post-quantique :
//! - TLS 1.3 natif hybride `X25519MLKEM768` (`tokio-rustls` + preuve `openssl s_client`)
//! - Rotation sans coupure des clés JWT `HS256` via en-tête `kid` obligatoire
//! - Migration transparente à la connexion d'un hash Argon2id legacy vers `v1:argon2id-owasp2024`
//! - (Feature `pq-experimental`) : signature JWT `ML-DSA-65` drop-in et chiffrement hybride `X25519+ML-KEM-768+AES-256-GCM`

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use http_body_util::BodyExt;
use rustls::{NamedGroup, ProtocolVersion, RootCertStore};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::process::Command;
use std::sync::Arc;
use sunustock_api::{
    AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router, serve_tls,
};
#[cfg(feature = "pq-experimental")]
use sunustock_application::DataCipher;
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, HealthService,
    PasswordHasher, PurchasingService, StockService, TokenService,
    UnavailablePaymentStatusProvider,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository,
    PgProductRepository, PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgStockRepository, PgStockUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
    SystemClock, build_pq_tls_client_config, build_pq_tls_server_config_from_pem,
    install_pq_crypto_provider,
};
#[cfg(feature = "pq-experimental")]
use sunustock_infrastructure::{HybridPqBackupCipher, HybridPqKeypair, MlDsa65TokenService};
use sunustock_shared::{AuthTokensResponse, MeResponse};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tower::ServiceExt;

const KEY_1_SECRET: &str = "sunustock-rotation-key-1-secret-at-least-32-bytes-long-ok";
const KEY_2_SECRET: &str = "sunustock-rotation-key-2-secret-at-least-32-bytes-long-ok";

fn build_app_with_tokens(pool: &PgPool, tokens: Arc<dyn TokenService>) -> (Router, AuthService) {
    let clock = Arc::new(SystemClock);
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let auth = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        audit_repo.clone(),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        tokens,
        clock.clone(),
    );
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-crypto-test-media"),
        )),
        Arc::new(ImagePhotoProcessor),
        clock.clone(),
    );
    let purchasing = PurchasingService::new(
        Arc::new(PgSupplierRepository::new(pool.clone())),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
        Arc::new(UnavailablePaymentStatusProvider),
        clock.clone(),
    );
    let stock = StockService::new(
        Arc::new(PgStockRepository::new(pool.clone())),
        Arc::new(PgTransferRepository::new(pool.clone())),
        Arc::new(PgInventoryRepository::new(pool.clone())),
        Arc::new(PgStockUnitOfWork::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock.clone(),
    );
    let audit = AuditService::new(audit_repo.clone(), audit_repo, clock.clone());
    let alerts = AlertService::new(
        Arc::new(PgAlertRuleRepository::new(pool.clone())),
        Arc::new(PgAlertRepository::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(PgRecipientResolver::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock.clone(),
    );
    let analytics = AnalyticsService::new(
        Arc::new(PgAnalyticsRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock,
    );
    let health = HealthService::new(
        SERVICE_NAME,
        SERVICE_VERSION,
        vec![Arc::new(PostgresReadinessProbe::new(pool.clone()))],
    );
    let security = SecurityHttpConfig {
        cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
        auth_rate_limit_per_second: 100,
        auth_rate_limit_burst: 100,
        refresh_ttl_seconds: 604_800,
        secure_cookies: false,
        ..SecurityHttpConfig::default()
    };
    let router = build_router(AppState::new(
        health,
        auth.clone(),
        catalog,
        purchasing,
        stock,
        audit,
        alerts,
        analytics,
        security,
    ));
    (router, auth)
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let req = if let Some(val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&val)?))?
    } else {
        builder.body(Body::empty())?
    };

    let response = app.clone().oneshot(req).await?;
    let status = response.status();
    let bytes = response.into_body().collect().await?.to_bytes();
    let text = String::from_utf8(bytes.to_vec())?;
    Ok((status, text))
}

fn decode_jwt_header(token: &str) -> Result<Value, Box<dyn std::error::Error>> {
    let header_b64 = token
        .split('.')
        .next()
        .ok_or("JWT malformé (en-tête absent)")?;
    let bytes = URL_SAFE_NO_PAD.decode(header_b64)?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[sqlx::test(migrations = "../../migrations")]
async fn tls_native_server_negotiates_hybrid_x25519_mlkem768_and_serves_health(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    install_pq_crypto_provider();
    let tokens = Arc::new(JwtTokenService::new(KEY_1_SECRET, 900, 604_800)?);
    let (router, _) = build_app_with_tokens(&pool, tokens);

    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();

    let tls_config = build_pq_tls_server_config_from_pem(cert_pem.as_bytes(), key_pem.as_bytes())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server_handle = tokio::spawn(async move {
        serve_tls(listener, tls_config, router, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    // 1. Client rustls/aws-lc-rs vérifie TLS 1.3 + groupe hybride X25519MLKEM768 + réponse GET /health
    let mut root_store = RootCertStore::empty();
    root_store.add(CertificateDer::from_pem_slice(cert_pem.as_bytes())?)?;
    let client_cfg = build_pq_tls_client_config(root_store)?;
    let connector = TlsConnector::from(client_cfg);

    let tcp = TcpStream::connect(addr).await?;
    let server_name = ServerName::try_from("localhost".to_owned())?;
    let mut tls = connector.connect(server_name, tcp).await?;

    let protocol = tls.get_ref().1.protocol_version();
    let kx_group = tls
        .get_ref()
        .1
        .negotiated_key_exchange_group()
        .map(rustls::crypto::SupportedKxGroup::name);
    assert_eq!(protocol, Some(ProtocolVersion::TLSv1_3));
    assert_eq!(kx_group, Some(NamedGroup::X25519MLKEM768));

    tls.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await?;
    tls.flush().await?;
    let mut response_bytes = Vec::new();
    tls.read_to_end(&mut response_bytes).await?;
    let response_text = String::from_utf8(response_bytes)?;
    assert!(
        response_text.starts_with("HTTP/1.1 200 OK"),
        "Réponse HTTPS /health inattendue: {response_text}"
    );
    assert!(
        response_text.contains("\"status\":\"ok\""),
        "Corps JSON /health inattendu: {response_text}"
    );
    assert!(
        response_text
            .to_ascii_lowercase()
            .contains("x-content-type-options: nosniff")
    );

    // 2. Si OpenSSL 3.5+ est présent sur l'hôte avec support X25519MLKEM768, vérification externe réelle
    // Exécuté via `spawn_blocking` pour ne pas bloquer le runtime mono-thread de `#[sqlx::test]`.
    let port = addr.port();
    let openssl_check = tokio::task::spawn_blocking(move || -> Result<Option<String>, String> {
        let Ok(groups_out) = Command::new("openssl")
            .args(["list", "-tls-groups"])
            .output()
        else {
            return Ok(None);
        };
        if !groups_out.status.success()
            || !String::from_utf8_lossy(&groups_out.stdout).contains("X25519MLKEM768")
        {
            return Ok(None);
        }

        let connect_target = format!("127.0.0.1:{port}");
        let output = Command::new("openssl")
            .args([
                "s_client",
                "-connect",
                &connect_target,
                "-servername",
                "localhost",
                "-tls1_3",
                "-groups",
                "X25519MLKEM768",
                "-brief",
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|err| format!("échec lancement openssl: {err}"))?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(Some(combined))
    })
    .await?
    .map_err(|err| format!("vérification openssl échouée: {err}"))?;

    if let Some(combined) = openssl_check {
        assert!(
            combined.contains("TLSv1.3") && combined.contains("X25519MLKEM768"),
            "OpenSSL n'a pas négocié TLSv1.3 + X25519MLKEM768:\n{combined}"
        );
    }

    let _ = shutdown_tx.send(());
    server_handle.await??;
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn jwt_kid_header_and_zero_downtime_key_rotation_e2e(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    // Phase 1 : émission sous clé active k1
    let tokens_k1 = Arc::new(JwtTokenService::with_keyring(
        "k1",
        vec![("k1".to_owned(), KEY_1_SECRET.to_owned())],
        900,
        604_800,
    )?);
    let (app_k1, auth_k1) = build_app_with_tokens(&pool, tokens_k1);
    auth_k1
        .create_initial_admin("Admin Rotation", "rot@sunustock.sn", "Casamance#2026!")
        .await?;

    let (st1, body1) = send_json(
        &app_k1,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "rot@sunustock.sn", "password": "Casamance#2026!" })),
    )
    .await?;
    assert_eq!(st1, StatusCode::OK);
    let session_k1: AuthTokensResponse = serde_json::from_str(&body1)?;

    let header_k1 = decode_jwt_header(&session_k1.access_token)?;
    assert_eq!(header_k1["alg"], "HS256");
    assert_eq!(header_k1["kid"], "k1");

    // Phase 2 : rotation vers clé active k2 tout en conservant k1 en vérification (zéro coupure)
    let tokens_k2_with_k1 = Arc::new(JwtTokenService::with_keyring(
        "k2",
        vec![
            ("k2".to_owned(), KEY_2_SECRET.to_owned()),
            ("k1".to_owned(), KEY_1_SECRET.to_owned()),
        ],
        900,
        604_800,
    )?);
    let (app_rot, _) = build_app_with_tokens(&pool, tokens_k2_with_k1);

    // L'ancien jeton k1 reste accepté sur /auth/me
    let (st_me_k1, body_me_k1) = send_json(
        &app_rot,
        Method::GET,
        "/api/v1/auth/me",
        Some(&session_k1.access_token),
        None,
    )
    .await?;
    assert_eq!(st_me_k1, StatusCode::OK);
    let me_k1: MeResponse = serde_json::from_str(&body_me_k1)?;
    assert_eq!(me_k1.user.email, "rot@sunustock.sn");

    // Un nouveau login émet désormais un jeton signé par k2
    let (st2, body2) = send_json(
        &app_rot,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "rot@sunustock.sn", "password": "Casamance#2026!" })),
    )
    .await?;
    assert_eq!(st2, StatusCode::OK);
    let session_k2: AuthTokensResponse = serde_json::from_str(&body2)?;

    let header_k2 = decode_jwt_header(&session_k2.access_token)?;
    assert_eq!(header_k2["alg"], "HS256");
    assert_eq!(header_k2["kid"], "k2");

    let (st_me_k2, _) = send_json(
        &app_rot,
        Method::GET,
        "/api/v1/auth/me",
        Some(&session_k2.access_token),
        None,
    )
    .await?;
    assert_eq!(st_me_k2, StatusCode::OK);

    // Phase 3 : retrait de k1 du trousseau -> les jetons k1 sont rejetés (401), k2 reste valide (200)
    let tokens_k2_only = Arc::new(JwtTokenService::with_keyring(
        "k2",
        vec![("k2".to_owned(), KEY_2_SECRET.to_owned())],
        900,
        604_800,
    )?);
    let (app_k2_only, _) = build_app_with_tokens(&pool, tokens_k2_only);

    let (st_old_rejected, _) = send_json(
        &app_k2_only,
        Method::GET,
        "/api/v1/auth/me",
        Some(&session_k1.access_token),
        None,
    )
    .await?;
    assert_eq!(st_old_rejected, StatusCode::UNAUTHORIZED);

    let (st_new_ok, _) = send_json(
        &app_k2_only,
        Method::GET,
        "/api/v1/auth/me",
        Some(&session_k2.access_token),
        None,
    )
    .await?;
    assert_eq!(st_new_ok, StatusCode::OK);

    // Jeton signé avec le bon secret k2 mais SANS champ `kid` -> rejeté (401)
    let mut header_no_kid = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
    header_no_kid.kid = None;
    let now = Utc::now().timestamp();
    let forged_no_kid = jsonwebtoken::encode(
        &header_no_kid,
        &json!({
            "sub": session_k2.user.id.to_string(),
            "role": "admin",
            "iat": now,
            "exp": now + 900,
            "jti": uuid::Uuid::now_v7().to_string(),
        }),
        &jsonwebtoken::EncodingKey::from_secret(KEY_2_SECRET.as_bytes()),
    )?;
    let (st_no_kid, _) = send_json(
        &app_k2_only,
        Method::GET,
        "/api/v1/auth/me",
        Some(&forged_no_kid),
        None,
    )
    .await?;
    assert_eq!(st_no_kid, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn transparent_argon2id_password_rehash_from_legacy_phc_on_login_e2e(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let tokens = Arc::new(JwtTokenService::new(KEY_1_SECRET, 900, 604_800)?);
    let (app, auth) = build_app_with_tokens(&pool, tokens);

    let admin = auth
        .create_initial_admin("Admin Legacy", "legacy@sunustock.sn", "Casamance#2026!")
        .await?;

    // Simule un ancien hash PHC brut (sans préfixe `v1:` et paramètres réduits m=8192,t=1,p=1)
    let weak_hasher = Argon2PasswordHasher::with_profile("v1:legacy-weak", 8_192, 1, 1)?;
    let weak_versioned = weak_hasher.hash("Casamance#2026!")?;
    let legacy_raw_phc = weak_versioned
        .strip_prefix("v1:legacy-weak:")
        .ok_or("préfixe de test absent")?
        .to_owned();
    assert!(legacy_raw_phc.starts_with("$argon2id$v=19$m=8192,t=1,p=1$"));

    sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
        .bind(&legacy_raw_phc)
        .bind(admin.id)
        .execute(&pool)
        .await?;

    // 1. Premier login : vérifie le hash legacy puis migre silencieusement vers v1:argon2id-owasp2024
    let (st1, body1) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "legacy@sunustock.sn", "password": "Casamance#2026!" })),
    )
    .await?;
    assert_eq!(st1, StatusCode::OK, "body={body1}");

    let migrated_hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(admin.id)
        .fetch_one(&pool)
        .await?;
    let active_alg = Argon2PasswordHasher::owasp_default().active_algorithm_id();
    let expected_prefix = format!("{active_alg}:$argon2id$v=19$m=19456,t=2,p=1$");
    assert!(
        migrated_hash.starts_with(&expected_prefix),
        "Hash migré inattendu: {migrated_hash}"
    );

    // Audit auth.password.rehashed présent et chaîne SHA-256 valide
    let (before_alg, after_alg): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT before_state->>'algorithm', after_state->>'algorithm' \
         FROM audit_log WHERE action = 'auth.password.rehashed' AND resource_id = $1",
    )
    .bind(admin.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(before_alg.as_deref(), Some("legacy:argon2id-phc"));
    assert_eq!(after_alg.as_deref(), Some("v1:argon2id-owasp2024"));

    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok, "Chaîne d'audit SHA-256 corrompue après rehachage");

    // 2. Second login : fonctionne avec le hash migré SANS déclencher de nouveau rehachage
    let (st2, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "legacy@sunustock.sn", "password": "Casamance#2026!" })),
    )
    .await?;
    assert_eq!(st2, StatusCode::OK);

    let hash_after_second_login: String =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
            .bind(admin.id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(hash_after_second_login, migrated_hash);

    let rehash_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE action = 'auth.password.rehashed' AND resource_id = $1",
    )
    .bind(admin.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(rehash_count, 1);

    Ok(())
}

#[cfg(feature = "pq-experimental")]
#[sqlx::test(migrations = "../../migrations")]
async fn ml_dsa_65_drop_in_http_auth_and_hybrid_backup_cipher_e2e(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let pq_tokens = Arc::new(MlDsa65TokenService::generate_ephemeral(
        "pq-k1", 900, 604_800,
    )?);
    let (app, auth) = build_app_with_tokens(&pool, pq_tokens);

    auth.create_initial_admin("Admin PQ", "pq@sunustock.sn", "Casamance#2026!")
        .await?;

    let (st_login, body_login) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "pq@sunustock.sn", "password": "Casamance#2026!" })),
    )
    .await?;
    assert_eq!(st_login, StatusCode::OK);
    let tokens: AuthTokensResponse = serde_json::from_str(&body_login)?;

    let header = decode_jwt_header(&tokens.access_token)?;
    assert_eq!(header["alg"], "ML-DSA-65");
    assert_eq!(header["kid"], "pq-k1");
    assert!(
        tokens.access_token.len() > 4_000,
        "Un JWS ML-DSA-65 doit dépasser 4 Ko (observé={})",
        tokens.access_token.len()
    );

    let (st_me, body_me) = send_json(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some(&tokens.access_token),
        None,
    )
    .await?;
    assert_eq!(st_me, StatusCode::OK);
    let me: MeResponse = serde_json::from_str(&body_me)?;
    assert_eq!(me.user.email, "pq@sunustock.sn");
    assert_eq!(me.user.role, "admin");

    // Vérification du chiffrement hybride expérimental de sauvegarde (X25519 + ML-KEM-768 + AES-256-GCM)
    let cipher = HybridPqBackupCipher::new(HybridPqKeypair::generate("bkp-pq-2026")?);
    let backup_payload = br#"{"export":"sunustock_ziguinchor","rows":42}"#;
    let aad = b"backup:2026-12-06";
    let envelope = cipher.encrypt(backup_payload, aad)?;
    assert_eq!(envelope.version, 1);
    assert_eq!(envelope.algorithm, cipher.algorithm_id());
    assert_eq!(envelope.key_id, "bkp-pq-2026");
    assert!(envelope.kem_header.is_some());

    let encoded = serde_json::to_string(&envelope)?;
    let decoded: sunustock_application::VersionedCiphertext = serde_json::from_str(&encoded)?;
    assert_eq!(cipher.decrypt(&decoded, aad)?, backup_payload);
    assert!(cipher.decrypt(&decoded, b"wrong-aad").is_err());

    Ok(())
}
