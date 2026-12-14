//! Configuration applicative fortement typée, chargée depuis les variables d'environnement.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use sunustock_application::{
    DEFAULT_REFRESH_GRACE_SECONDS, MAX_REFRESH_GRACE_SECONDS, MIN_REFRESH_GRACE_SECONDS,
};
use sunustock_domain::{
    CompanyProfile, DEFAULT_MAX_CONCURRENT_REPORTS, DEFAULT_MAX_PDF_ROWS, DEFAULT_MAX_XLSX_ROWS,
};
use thiserror::Error;

/// Erreurs de chargement et validation de la configuration.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    /// Variable obligatoire absente ou vide.
    #[error("variable d'environnement obligatoire manquante: {0}")]
    MissingVar(&'static str),
    /// Valeur invalide pour une variable typée.
    #[error("valeur invalide pour {var}: {reason}")]
    InvalidValue {
        /// Nom de la variable d'environnement.
        var: &'static str,
        /// Raison de l'invalidité.
        reason: String,
    },
}

/// Environnement d'exécution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnv {
    /// Développement local.
    Development,
    /// Exécution de tests automatisés.
    Test,
    /// Environnement de production.
    Production,
}

impl AppEnv {
    fn parse(raw: &str) -> Result<Self, ConfigError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "development" | "dev" => Ok(Self::Development),
            "test" => Ok(Self::Test),
            "production" | "prod" => Ok(Self::Production),
            other => Err(ConfigError::InvalidValue {
                var: "APP_ENV",
                reason: format!(
                    "environnement inconnu '{other}' (attendu: development|test|production)"
                ),
            }),
        }
    }
}

/// Format de sortie des logs `tracing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    /// Logs structurés JSON (défaut production & conteneurs).
    Json,
    /// Format lisible humain pour le terminal local.
    Pretty,
}

impl LogFormat {
    fn parse(raw: &str) -> Result<Self, ConfigError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "json" => Ok(Self::Json),
            "pretty" => Ok(Self::Pretty),
            other => Err(ConfigError::InvalidValue {
                var: "LOG_FORMAT",
                reason: format!("format inconnu '{other}' (attendu: json|pretty)"),
            }),
        }
    }
}

/// Mode de signature des jetons d'accès (`TOKEN_SIGNING_MODE`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TokenSigningMode {
    /// Mode de production par défaut : JWT `HS256` (`HMAC-SHA256`, secret ≥ 256 bits + rotation `kid`).
    #[default]
    Hs256,
    /// Mode expérimental post-quantique `ML-DSA-65` (FIPS 204) : nécessite la feature Cargo
    /// `pq-experimental` — **NON recommandé en production** (crate non auditée, signatures ~3,3 Ko).
    MlDsa65Experimental,
}

impl TokenSigningMode {
    fn parse(raw: &str) -> Result<Self, ConfigError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hs256" => Ok(Self::Hs256),
            "ml-dsa-65-experimental" | "mldsa65-experimental" => Ok(Self::MlDsa65Experimental),
            other => Err(ConfigError::InvalidValue {
                var: "TOKEN_SIGNING_MODE",
                reason: format!("mode inconnu '{other}' (attendu: hs256|ml-dsa-65-experimental)"),
            }),
        }
    }

    /// Représentation canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hs256 => "hs256",
            Self::MlDsa65Experimental => "ml-dsa-65-experimental",
        }
    }
}

/// Mode d'exécution de la passerelle de règlement fournisseur Wave (`WAVE_GATEWAY_MODE`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WaveGatewayMode {
    /// Simulation déterministe en mémoire (défaut sûr hors contrat partenaire Wave).
    #[default]
    Mock,
    /// Client HTTP vers un endpoint Wave Sandbox explicitement fourni via `WAVE_API_URL`
    /// (**FORMAT À VALIDER** sur la documentation officielle / portail partenaire Wave).
    Sandbox,
}

impl WaveGatewayMode {
    fn parse(raw: &str) -> Result<Self, ConfigError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mock" => Ok(Self::Mock),
            "sandbox" => Ok(Self::Sandbox),
            other => Err(ConfigError::InvalidValue {
                var: "WAVE_GATEWAY_MODE",
                reason: format!("mode inconnu '{other}' (attendu: mock|sandbox)"),
            }),
        }
    }

    /// Représentation canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mock => "mock",
            Self::Sandbox => "sandbox",
        }
    }
}

/// Configuration globale de `SunuStock`.
#[derive(Clone, PartialEq, Eq)]
pub struct AppConfig {
    /// Environnement d'exécution.
    pub app_env: AppEnv,
    /// Adresse IP d'écoute HTTP/HTTPS.
    pub app_host: IpAddr,
    /// Port TCP d'écoute HTTP/HTTPS.
    pub app_port: u16,
    /// Chaîne de connexion PostgreSQL.
    pub database_url: String,
    /// Nombre maximal de connexions dans le pool `SQLx`.
    pub database_max_connections: u32,
    /// Secret actif de signature JWT (minimum 32 octets / 256 bits).
    pub jwt_secret: String,
    /// Identifiant de clé active (`kid`) inséré dans l'en-tête JWT (défaut `"k1"`).
    pub jwt_active_kid: String,
    /// Clés précédentes conservées en vérification pour rotation sans coupure (`(kid, secret)`).
    pub jwt_previous_keys: Vec<(String, String)>,
    /// Mode de signature des jetons d'accès (`hs256` par défaut ; `ml-dsa-65-experimental` opt-in).
    pub token_signing_mode: TokenSigningMode,
    /// Durée de vie du jeton d'accès en secondes.
    pub jwt_access_ttl_seconds: u64,
    /// Durée de vie du jeton de rafraîchissement en secondes.
    pub jwt_refresh_ttl_seconds: u64,
    /// Chemin optionnel du certificat PEM pour terminaison TLS native (`rustls` + `aws-lc-rs`).
    pub tls_cert_path: Option<PathBuf>,
    /// Chemin optionnel de la clé privée PEM pour terminaison TLS native.
    pub tls_key_path: Option<PathBuf>,
    /// Filtre `tracing` (ex. `info,sunustock_api=debug`).
    pub rust_log: String,
    /// Format des logs (`json` par défaut).
    pub log_format: LogFormat,
    /// Hôte SMTP pour les alertes email (ex. `mailpit` en dev).
    pub smtp_host: String,
    /// Port SMTP.
    pub smtp_port: u16,
    /// Identifiant SMTP optionnel (requis si authentification SMTP activée en prod).
    pub smtp_user: Option<String>,
    /// Mot de passe SMTP optionnel (jamais affiché dans `Debug`).
    pub smtp_password: Option<String>,
    /// Adresse expéditeur des alertes email (ex. `alertes@sunustock.sn`).
    pub smtp_from: String,
    /// Active STARTTLS sur la connexion SMTP (`false` pour Mailpit local).
    pub smtp_use_tls: bool,
    /// Fournisseur SMS configuré (`console`, `sandbox`, `twilio`, `sendflash`).
    pub sms_provider: String,
    /// URL d'API du fournisseur SMS (`SMS_API_URL`, utilisée par `SendFlash` ou sandbox).
    pub sms_api_url: String,
    /// Clé API du fournisseur SMS (`SMS_API_KEY`, jamais affichée dans `Debug`).
    pub sms_api_key: Option<String>,
    /// Identifiant expéditeur SMS (`SMS_SENDER_ID`, défaut `SunuStock`).
    pub sms_sender_id: String,
    /// `TWILIO_ACCOUNT_SID` (référence SMS production/sandbox Twilio).
    pub twilio_account_sid: Option<String>,
    /// `TWILIO_AUTH_TOKEN` (jamais affiché dans `Debug`).
    pub twilio_auth_token: Option<String>,
    /// Numéro expéditeur Twilio (`TWILIO_FROM`, format E.164).
    pub twilio_from: Option<String>,
    /// URL de base Twilio (défaut `https://api.twilio.com`, surchargeable pour sandbox/tests).
    pub twilio_base_url: String,
    /// Plafond journalier de SMS par destinataire (défaut `20` par jour civil `Africa/Dakar`).
    pub sms_daily_limit_per_recipient: u32,
    /// Cadence de polling `domain_events_outbox` par `sunustock-worker` en millisecondes (défaut `500`).
    pub worker_outbox_poll_ms: u64,
    /// Cadence de polling `notification_outbox` par `sunustock-worker` en millisecondes (défaut `1000`).
    pub worker_dispatch_poll_ms: u64,
    /// Expression CRON du balayage quotidien en fuseau `Africa/Dakar` (défaut `0 0 7 * * *`).
    pub worker_sweep_cron: String,
    /// Durée du lease `processing` avant reprise après crash en secondes (défaut `60`).
    pub worker_processing_lease_secs: i64,
    /// Mode de la passerelle Wave (`mock` par défaut ; `sandbox` exige `WAVE_API_URL`, Amendement 2).
    pub wave_gateway_mode: WaveGatewayMode,
    /// URL explicite de l'API Wave (`WAVE_API_URL`, obligatoire en mode `sandbox`, aucun défaut inventé).
    pub wave_api_url: Option<String>,
    /// Clé API Wave (`WAVE_API_KEY`, jamais affichée dans `Debug`, refusée si clé `prod` hors production).
    pub wave_api_key: Option<String>,
    /// Secret HMAC-SHA256 de signature webhook (`WAVE_WEBHOOK_SECRET`, jamais affiché dans `Debug`).
    pub wave_webhook_secret: String,
    /// Fenêtre anti-rejeu tolérée (secondes) pour l'en-tête `Wave-Signature` (défaut `300`).
    pub wave_webhook_tolerance_secs: i64,
    /// Timeout HTTP sortant vers la passerelle Wave en millisecondes (défaut `8000`).
    pub wave_http_timeout_ms: u64,
    /// Nombre maximal de retries bornés sur erreurs 5xx/réseau Wave (défaut `2`, max `5`).
    pub wave_http_max_retries: u32,
    /// Cadence de rechargement du rate-limiter dédié `/webhooks/wave` (req/s, défaut `10`).
    pub wave_webhook_rate_limit_per_second: u64,
    /// Rafale maximale par IP sur `/webhooks/wave` (défaut `30`).
    pub wave_webhook_rate_limit_burst: u32,
    /// Cadence de réconciliation des paiements `pending/initiated` par le worker en secondes (défaut `60`).
    pub worker_payment_reconcile_poll_secs: u64,
    /// Âge minimal (secondes) d'un paiement `initiated` avant réconciliation worker (défaut `120`).
    pub worker_payment_reconcile_min_age_secs: i64,
    /// Origines CORS explicitement autorisées (séparées par virgules dans `CORS_ALLOWED_ORIGINS`).
    pub cors_allowed_origins: Vec<String>,
    /// Active l'attribut `Secure` sur le cookie refresh `HttpOnly` (`COOKIE_SECURE`, `true` obligatoire en prod).
    pub cookie_secure: bool,
    /// Fenêtre de grâce concurrente (secondes, `10..=30`) sur rotation du refresh token (`AUTH_REFRESH_GRACE_SECONDS`).
    pub auth_refresh_grace_seconds: u64,
    /// Cadence de rechargement du rate-limiter `/auth/*` (requêtes/seconde).
    pub auth_rate_limit_per_second: u64,
    /// Rafale maximale autorisée par IP sur `/auth/*`.
    pub auth_rate_limit_burst: u32,
    /// Répertoire racine du stockage média local (`MEDIA_ROOT`, défaut `./storage/media`).
    pub media_root: PathBuf,
    /// Profil entreprise affiché dans les exports PDF/XLSX (valeurs de substitution explicites par défaut).
    pub company_profile: CompanyProfile,
    /// Plafond maximal de lignes pour les exports PDF (`REPORT_MAX_PDF_ROWS`, défaut `2000`).
    pub report_max_pdf_rows: usize,
    /// Plafond maximal de lignes pour les exports `.xlsx` (`REPORT_MAX_XLSX_ROWS`, défaut `10000`).
    pub report_max_xlsx_rows: usize,
    /// Nombre maximal d'exports PDF/XLSX simultanés (`REPORT_MAX_CONCURRENT`, défaut `4`).
    pub report_max_concurrent: usize,
    /// Active l'exposition de `/swagger-ui` et `/api-docs/openapi.json` (`OPENAPI_ENABLED`, `false` par défaut en production).
    pub openapi_enabled: bool,
    /// URL publique optionnelle ajoutée au bloc `servers` `OpenAPI` (`OPENAPI_SERVER_URL`).
    pub openapi_server_url: Option<String>,
    /// Répertoire du bundle frontend statique servi en mono-origine par `sunustock-api` (`FRONTEND_DIST_DIR`).
    pub frontend_dist_dir: Option<PathBuf>,
}

impl fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppConfig")
            .field("app_env", &self.app_env)
            .field("app_host", &self.app_host)
            .field("app_port", &self.app_port)
            .field("database_url", &"[REDACTED]")
            .field("database_max_connections", &self.database_max_connections)
            .field("jwt_active_kid", &self.jwt_active_kid)
            .field("jwt_secret", &"[REDACTED]")
            .field("jwt_previous_keys_count", &self.jwt_previous_keys.len())
            .field("token_signing_mode", &self.token_signing_mode)
            .field("tls_enabled", &self.tls_cert_path.is_some())
            .field("log_format", &self.log_format)
            .field("smtp_host", &self.smtp_host)
            .field("smtp_port", &self.smtp_port)
            .field("smtp_password", &"[REDACTED]")
            .field("sms_provider", &self.sms_provider)
            .field("sms_api_key", &"[REDACTED]")
            .field("twilio_auth_token", &"[REDACTED]")
            .field(
                "sms_daily_limit_per_recipient",
                &self.sms_daily_limit_per_recipient,
            )
            .field("worker_sweep_cron", &self.worker_sweep_cron)
            .field("wave_gateway_mode", &self.wave_gateway_mode)
            .field("wave_api_url", &self.wave_api_url)
            .field("wave_api_key", &"[REDACTED]")
            .field("wave_webhook_secret", &"[REDACTED]")
            .field(
                "wave_webhook_tolerance_secs",
                &self.wave_webhook_tolerance_secs,
            )
            .field("openapi_enabled", &self.openapi_enabled)
            .field("openapi_server_url", &self.openapi_server_url)
            .field("frontend_dist_dir", &self.frontend_dist_dir)
            .field("cookie_secure", &self.cookie_secure)
            .field(
                "auth_refresh_grace_seconds",
                &self.auth_refresh_grace_seconds,
            )
            .finish_non_exhaustive()
    }
}

impl AppConfig {
    /// Charge le fichier `.env` s'il est présent puis lit les variables d'environnement.
    pub fn from_env() -> Result<Self, ConfigError> {
        let _ = dotenvy::dotenv();
        let vars: HashMap<String, String> = std::env::vars().collect();
        Self::from_map(&vars)
    }

    /// Construit et valide la configuration depuis un dictionnaire clé/valeur (pur & testable).
    pub fn from_map(vars: &HashMap<String, String>) -> Result<Self, ConfigError> {
        let app_env = match get_opt(vars, "APP_ENV") {
            Some(v) => AppEnv::parse(v)?,
            None => AppEnv::Development,
        };

        let (app_host, app_port, database_url, database_max_connections) =
            parse_core_network_and_db_settings(vars)?;
        let (jwt_secret, jwt_active_kid, jwt_previous_keys, token_signing_mode) =
            parse_jwt_settings(vars)?;
        let (tls_cert_path, tls_key_path) = parse_tls_paths(vars)?;
        let jwt_access_ttl_seconds = parse_or_default::<u64>(vars, "JWT_ACCESS_TTL_SECONDS", 900)?;
        let jwt_refresh_ttl_seconds =
            parse_or_default::<u64>(vars, "JWT_REFRESH_TTL_SECONDS", 604_800)?;
        let rust_log = get_opt(vars, "RUST_LOG")
            .unwrap_or("info,sunustock_api=debug,sunustock_worker=debug")
            .to_owned();
        let log_format = match get_opt(vars, "LOG_FORMAT") {
            Some(v) => LogFormat::parse(v)?,
            None => LogFormat::Json,
        };
        let notif = parse_notification_and_worker_settings(vars)?;
        let wave = parse_wave_settings(vars, app_env)?;
        let http_sec = parse_http_security_settings(vars, app_env, tls_cert_path.is_some())?;
        let media_root = PathBuf::from(get_opt(vars, "MEDIA_ROOT").unwrap_or("./storage/media"));
        let report_cfg = parse_report_settings(vars)?;
        let (openapi_enabled, openapi_server_url) = parse_openapi_settings(vars, app_env)?;
        let frontend_dist_dir = match get_opt(vars, "FRONTEND_DIST_DIR") {
            Some(raw) => {
                if raw.contains('\0') {
                    return Err(ConfigError::InvalidValue {
                        var: "FRONTEND_DIST_DIR",
                        reason: "caractère NUL interdit dans le chemin".to_owned(),
                    });
                }
                Some(PathBuf::from(raw))
            }
            None => None,
        };

        Ok(Self {
            app_env,
            app_host,
            app_port,
            database_url,
            database_max_connections,
            jwt_secret,
            jwt_active_kid,
            jwt_previous_keys,
            token_signing_mode,
            jwt_access_ttl_seconds,
            jwt_refresh_ttl_seconds,
            tls_cert_path,
            tls_key_path,
            rust_log,
            log_format,
            smtp_host: notif.smtp_host,
            smtp_port: notif.smtp_port,
            smtp_user: notif.smtp_user,
            smtp_password: notif.smtp_password,
            smtp_from: notif.smtp_from,
            smtp_use_tls: notif.smtp_use_tls,
            sms_provider: notif.sms_provider,
            sms_api_url: notif.sms_api_url,
            sms_api_key: notif.sms_api_key,
            sms_sender_id: notif.sms_sender_id,
            twilio_account_sid: notif.twilio_account_sid,
            twilio_auth_token: notif.twilio_auth_token,
            twilio_from: notif.twilio_from,
            twilio_base_url: notif.twilio_base_url,
            sms_daily_limit_per_recipient: notif.sms_daily_limit_per_recipient,
            worker_outbox_poll_ms: notif.worker_outbox_poll_ms,
            worker_dispatch_poll_ms: notif.worker_dispatch_poll_ms,
            worker_sweep_cron: notif.worker_sweep_cron,
            worker_processing_lease_secs: notif.worker_processing_lease_secs,
            wave_gateway_mode: wave.gateway_mode,
            wave_api_url: wave.api_url,
            wave_api_key: wave.api_key,
            wave_webhook_secret: wave.webhook_secret,
            wave_webhook_tolerance_secs: wave.webhook_tolerance_secs,
            wave_http_timeout_ms: wave.http_timeout_ms,
            wave_http_max_retries: wave.http_max_retries,
            wave_webhook_rate_limit_per_second: wave.webhook_rate_limit_per_second,
            wave_webhook_rate_limit_burst: wave.webhook_rate_limit_burst,
            worker_payment_reconcile_poll_secs: wave.worker_payment_reconcile_poll_secs,
            worker_payment_reconcile_min_age_secs: wave.worker_payment_reconcile_min_age_secs,
            cors_allowed_origins: http_sec.cors_allowed_origins,
            cookie_secure: http_sec.cookie_secure,
            auth_refresh_grace_seconds: http_sec.auth_refresh_grace_seconds,
            auth_rate_limit_per_second: http_sec.auth_rate_limit_per_second,
            auth_rate_limit_burst: http_sec.auth_rate_limit_burst,
            media_root,
            company_profile: report_cfg.company_profile,
            report_max_pdf_rows: report_cfg.max_pdf_rows,
            report_max_xlsx_rows: report_cfg.max_xlsx_rows,
            report_max_concurrent: report_cfg.max_concurrent,
            openapi_enabled,
            openapi_server_url,
            frontend_dist_dir,
        })
    }

    /// Construit le trousseau complet des clés JWT `(kid, secret)` (clé active + clés précédentes).
    #[must_use]
    pub fn jwt_keyring(&self) -> Vec<(String, String)> {
        let mut keyring = Vec::with_capacity(1 + self.jwt_previous_keys.len());
        keyring.push((self.jwt_active_kid.clone(), self.jwt_secret.clone()));
        keyring.extend(self.jwt_previous_keys.iter().cloned());
        keyring
    }

    /// Retourne l'adresse socket complète (`host:port`) d'écoute HTTP/HTTPS.
    #[must_use]
    pub const fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.app_host, self.app_port)
    }
}

fn parse_core_network_and_db_settings(
    vars: &HashMap<String, String>,
) -> Result<(IpAddr, u16, String, u32), ConfigError> {
    let host_raw = get_opt(vars, "APP_HOST").unwrap_or("0.0.0.0");
    let app_host: IpAddr = host_raw.parse().map_err(|_| ConfigError::InvalidValue {
        var: "APP_HOST",
        reason: format!("adresse IP invalide '{host_raw}'"),
    })?;
    let app_port = parse_or_default::<u16>(vars, "APP_PORT", 8080)?;
    if app_port == 0 {
        return Err(ConfigError::InvalidValue {
            var: "APP_PORT",
            reason: "le port ne peut pas être 0".to_owned(),
        });
    }
    let database_url = get_required(vars, "DATABASE_URL")?;
    if !database_url.starts_with("postgres://") && !database_url.starts_with("postgresql://") {
        return Err(ConfigError::InvalidValue {
            var: "DATABASE_URL",
            reason: "doit commencer par postgres:// ou postgresql://".to_owned(),
        });
    }
    let database_max_connections = parse_or_default::<u32>(vars, "DATABASE_MAX_CONNECTIONS", 10)?;
    if database_max_connections == 0 {
        return Err(ConfigError::InvalidValue {
            var: "DATABASE_MAX_CONNECTIONS",
            reason: "doit être >= 1".to_owned(),
        });
    }
    Ok((app_host, app_port, database_url, database_max_connections))
}

struct WaveSettings {
    gateway_mode: WaveGatewayMode,
    api_url: Option<String>,
    api_key: Option<String>,
    webhook_secret: String,
    webhook_tolerance_secs: i64,
    http_timeout_ms: u64,
    http_max_retries: u32,
    webhook_rate_limit_per_second: u64,
    webhook_rate_limit_burst: u32,
    worker_payment_reconcile_poll_secs: u64,
    worker_payment_reconcile_min_age_secs: i64,
}

fn looks_like_production_wave_secret(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.contains("wave_prod")
        || lower.contains("wave_live")
        || lower.contains("_prod_")
        || lower.contains("_live_")
        || lower.contains("sk_live")
        || lower.contains("pk_live")
        || lower.contains("whsec_live")
        || lower.contains("whsec_prod")
        || lower.starts_with("prod_")
        || lower.starts_with("prod-")
        || lower.starts_with("live_")
        || lower.starts_with("live-")
        || lower.ends_with("_prod")
        || lower.ends_with("_live")
}

fn looks_like_placeholder_secret(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.contains("placeholder") || lower.contains("change_me") || lower.contains("changeme")
}

fn parse_wave_settings(
    vars: &HashMap<String, String>,
    app_env: AppEnv,
) -> Result<WaveSettings, ConfigError> {
    let gateway_mode = match get_opt(vars, "WAVE_GATEWAY_MODE") {
        Some(v) => WaveGatewayMode::parse(v)?,
        None => WaveGatewayMode::Mock,
    };
    let (api_url, api_key, webhook_secret) = parse_wave_credentials(vars, app_env, gateway_mode)?;
    let limits = parse_wave_runtime_limits(vars)?;

    Ok(WaveSettings {
        gateway_mode,
        api_url,
        api_key,
        webhook_secret,
        webhook_tolerance_secs: limits.webhook_tolerance_secs,
        http_timeout_ms: limits.http_timeout_ms,
        http_max_retries: limits.http_max_retries,
        webhook_rate_limit_per_second: limits.webhook_rate_limit_per_second,
        webhook_rate_limit_burst: limits.webhook_rate_limit_burst,
        worker_payment_reconcile_poll_secs: limits.worker_payment_reconcile_poll_secs,
        worker_payment_reconcile_min_age_secs: limits.worker_payment_reconcile_min_age_secs,
    })
}

fn parse_wave_credentials(
    vars: &HashMap<String, String>,
    app_env: AppEnv,
    gateway_mode: WaveGatewayMode,
) -> Result<(Option<String>, Option<String>, String), ConfigError> {
    let api_url = get_opt(vars, "WAVE_API_URL").map(ToOwned::to_owned);
    let api_key = get_opt(vars, "WAVE_API_KEY").map(ToOwned::to_owned);
    let webhook_secret_opt = get_opt(vars, "WAVE_WEBHOOK_SECRET").map(ToOwned::to_owned);

    if app_env != AppEnv::Production {
        if api_key
            .as_deref()
            .is_some_and(looks_like_production_wave_secret)
        {
            return Err(ConfigError::InvalidValue {
                var: "WAVE_API_KEY",
                reason:
                    "une clé Wave de type production est interdite lorsque APP_ENV != production"
                        .to_owned(),
            });
        }
        if webhook_secret_opt
            .as_deref()
            .is_some_and(looks_like_production_wave_secret)
        {
            return Err(ConfigError::InvalidValue {
                var: "WAVE_WEBHOOK_SECRET",
                reason: "un secret webhook Wave de type production est interdit lorsque APP_ENV != production"
                    .to_owned(),
            });
        }
    }

    let webhook_secret = match gateway_mode {
        WaveGatewayMode::Sandbox => {
            let url = api_url
                .as_deref()
                .ok_or(ConfigError::MissingVar("WAVE_API_URL"))?;
            let allow_local_http = app_env != AppEnv::Production
                && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"));
            if !url.starts_with("https://") && !allow_local_http {
                return Err(ConfigError::InvalidValue {
                    var: "WAVE_API_URL",
                    reason: "doit utiliser https:// (http://127.0.0.1 ou localhost autorisé uniquement hors production)"
                        .to_owned(),
                });
            }
            let key = api_key
                .as_deref()
                .ok_or(ConfigError::MissingVar("WAVE_API_KEY"))?;
            let secret =
                webhook_secret_opt.ok_or(ConfigError::MissingVar("WAVE_WEBHOOK_SECRET"))?;
            if secret.len() < 16 {
                return Err(ConfigError::InvalidValue {
                    var: "WAVE_WEBHOOK_SECRET",
                    reason: "doit contenir au moins 16 caractères en mode sandbox".to_owned(),
                });
            }
            if app_env == AppEnv::Production
                && (looks_like_placeholder_secret(key) || looks_like_placeholder_secret(&secret))
            {
                return Err(ConfigError::InvalidValue {
                    var: "WAVE_API_KEY",
                    reason: "les clés placeholder sont interdites en production".to_owned(),
                });
            }
            secret
        }
        WaveGatewayMode::Mock => webhook_secret_opt
            .unwrap_or_else(|| "wave_dev_mock_webhook_hmac_secret_32chars_min".to_owned()),
    };
    Ok((api_url, api_key, webhook_secret))
}

struct WaveRuntimeLimits {
    webhook_tolerance_secs: i64,
    http_timeout_ms: u64,
    http_max_retries: u32,
    webhook_rate_limit_per_second: u64,
    webhook_rate_limit_burst: u32,
    worker_payment_reconcile_poll_secs: u64,
    worker_payment_reconcile_min_age_secs: i64,
}

fn parse_wave_runtime_limits(
    vars: &HashMap<String, String>,
) -> Result<WaveRuntimeLimits, ConfigError> {
    let webhook_tolerance_secs = parse_or_default::<i64>(vars, "WAVE_WEBHOOK_TOLERANCE_SECS", 300)?;
    if webhook_tolerance_secs < 1 {
        return Err(ConfigError::InvalidValue {
            var: "WAVE_WEBHOOK_TOLERANCE_SECS",
            reason: "doit être >= 1 seconde".to_owned(),
        });
    }
    let http_timeout_ms = parse_or_default::<u64>(vars, "WAVE_HTTP_TIMEOUT_MS", 8_000)?;
    if http_timeout_ms < 100 {
        return Err(ConfigError::InvalidValue {
            var: "WAVE_HTTP_TIMEOUT_MS",
            reason: "doit être >= 100 ms".to_owned(),
        });
    }
    let http_max_retries = parse_or_default::<u32>(vars, "WAVE_HTTP_MAX_RETRIES", 2)?;
    if http_max_retries > 5 {
        return Err(ConfigError::InvalidValue {
            var: "WAVE_HTTP_MAX_RETRIES",
            reason: "plafonné à 5 retries maximum".to_owned(),
        });
    }
    let webhook_rate_limit_per_second =
        parse_or_default::<u64>(vars, "WAVE_WEBHOOK_RATE_LIMIT_PER_SECOND", 10)?;
    let webhook_rate_limit_burst =
        parse_or_default::<u32>(vars, "WAVE_WEBHOOK_RATE_LIMIT_BURST", 30)?;
    if webhook_rate_limit_per_second == 0 || webhook_rate_limit_burst == 0 {
        return Err(ConfigError::InvalidValue {
            var: "WAVE_WEBHOOK_RATE_LIMIT_BURST",
            reason: "le débit et la rafale webhook doivent être >= 1".to_owned(),
        });
    }
    let worker_payment_reconcile_poll_secs =
        parse_or_default::<u64>(vars, "WORKER_PAYMENT_RECONCILE_POLL_SECS", 60)?;
    if worker_payment_reconcile_poll_secs == 0 {
        return Err(ConfigError::InvalidValue {
            var: "WORKER_PAYMENT_RECONCILE_POLL_SECS",
            reason: "doit être >= 1 seconde".to_owned(),
        });
    }
    let worker_payment_reconcile_min_age_secs =
        parse_or_default::<i64>(vars, "WORKER_PAYMENT_RECONCILE_MIN_AGE_SECS", 120)?;
    if worker_payment_reconcile_min_age_secs < 0 {
        return Err(ConfigError::InvalidValue {
            var: "WORKER_PAYMENT_RECONCILE_MIN_AGE_SECS",
            reason: "doit être >= 0 seconde".to_owned(),
        });
    }
    Ok(WaveRuntimeLimits {
        webhook_tolerance_secs,
        http_timeout_ms,
        http_max_retries,
        webhook_rate_limit_per_second,
        webhook_rate_limit_burst,
        worker_payment_reconcile_poll_secs,
        worker_payment_reconcile_min_age_secs,
    })
}

struct ReportSettings {
    company_profile: CompanyProfile,
    max_pdf_rows: usize,
    max_xlsx_rows: usize,
    max_concurrent: usize,
}

fn parse_report_settings(vars: &HashMap<String, String>) -> Result<ReportSettings, ConfigError> {
    let defaults = CompanyProfile::placeholder_default();
    let company_profile = CompanyProfile {
        name: get_opt(vars, "COMPANY_NAME")
            .unwrap_or(&defaults.name)
            .to_owned(),
        ninea: get_opt(vars, "COMPANY_NINEA")
            .unwrap_or(&defaults.ninea)
            .to_owned(),
        rccm: get_opt(vars, "COMPANY_RCCM")
            .unwrap_or(&defaults.rccm)
            .to_owned(),
        address: get_opt(vars, "COMPANY_ADDRESS")
            .unwrap_or(&defaults.address)
            .to_owned(),
        phone: get_opt(vars, "COMPANY_PHONE")
            .unwrap_or(&defaults.phone)
            .to_owned(),
        email: get_opt(vars, "COMPANY_EMAIL")
            .unwrap_or(&defaults.email)
            .to_owned(),
        legal_footer: get_opt(vars, "COMPANY_LEGAL_FOOTER")
            .unwrap_or(&defaults.legal_footer)
            .to_owned(),
    };
    let max_pdf_rows =
        parse_or_default::<usize>(vars, "REPORT_MAX_PDF_ROWS", DEFAULT_MAX_PDF_ROWS)?;
    let max_xlsx_rows =
        parse_or_default::<usize>(vars, "REPORT_MAX_XLSX_ROWS", DEFAULT_MAX_XLSX_ROWS)?;
    let max_concurrent = parse_or_default::<usize>(
        vars,
        "REPORT_MAX_CONCURRENT",
        DEFAULT_MAX_CONCURRENT_REPORTS,
    )?;
    if max_pdf_rows == 0 || max_xlsx_rows == 0 || max_concurrent == 0 {
        return Err(ConfigError::InvalidValue {
            var: "REPORT_MAX_PDF_ROWS",
            reason: "les plafonds d'export et de concurrence doivent être >= 1".to_owned(),
        });
    }
    Ok(ReportSettings {
        company_profile,
        max_pdf_rows,
        max_xlsx_rows,
        max_concurrent,
    })
}

struct HttpSecuritySettings {
    cors_allowed_origins: Vec<String>,
    cookie_secure: bool,
    auth_refresh_grace_seconds: u64,
    auth_rate_limit_per_second: u64,
    auth_rate_limit_burst: u32,
}

fn parse_http_security_settings(
    vars: &HashMap<String, String>,
    app_env: AppEnv,
    has_tls: bool,
) -> Result<HttpSecuritySettings, ConfigError> {
    let cors_allowed_origins: Vec<String> = get_opt(vars, "CORS_ALLOWED_ORIGINS")
        .unwrap_or("http://localhost:8081")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();

    let default_cookie_secure = app_env == AppEnv::Production || has_tls;
    let cookie_secure = parse_bool_or_default(vars, "COOKIE_SECURE", default_cookie_secure)?;
    if app_env == AppEnv::Production && !cookie_secure {
        return Err(ConfigError::InvalidValue {
            var: "COOKIE_SECURE",
            reason: "COOKIE_SECURE=false est interdit lorsque APP_ENV=production".to_owned(),
        });
    }

    let auth_refresh_grace_seconds = parse_or_default::<u64>(
        vars,
        "AUTH_REFRESH_GRACE_SECONDS",
        DEFAULT_REFRESH_GRACE_SECONDS,
    )?;
    if !(MIN_REFRESH_GRACE_SECONDS..=MAX_REFRESH_GRACE_SECONDS)
        .contains(&auth_refresh_grace_seconds)
    {
        return Err(ConfigError::InvalidValue {
            var: "AUTH_REFRESH_GRACE_SECONDS",
            reason: format!(
                "doit être compris entre {MIN_REFRESH_GRACE_SECONDS} et {MAX_REFRESH_GRACE_SECONDS} secondes"
            ),
        });
    }

    let auth_rate_limit_per_second =
        parse_or_default::<u64>(vars, "AUTH_RATE_LIMIT_PER_SECOND", 6)?;
    let auth_rate_limit_burst = parse_or_default::<u32>(vars, "AUTH_RATE_LIMIT_BURST", 10)?;
    if auth_rate_limit_per_second == 0 || auth_rate_limit_burst == 0 {
        return Err(ConfigError::InvalidValue {
            var: "AUTH_RATE_LIMIT_BURST",
            reason: "le débit et la rafale doivent être >= 1".to_owned(),
        });
    }

    Ok(HttpSecuritySettings {
        cors_allowed_origins,
        cookie_secure,
        auth_refresh_grace_seconds,
        auth_rate_limit_per_second,
        auth_rate_limit_burst,
    })
}

struct NotificationAndWorkerSettings {
    smtp_host: String,
    smtp_port: u16,
    smtp_user: Option<String>,
    smtp_password: Option<String>,
    smtp_from: String,
    smtp_use_tls: bool,
    sms_provider: String,
    sms_api_url: String,
    sms_api_key: Option<String>,
    sms_sender_id: String,
    twilio_account_sid: Option<String>,
    twilio_auth_token: Option<String>,
    twilio_from: Option<String>,
    twilio_base_url: String,
    sms_daily_limit_per_recipient: u32,
    worker_outbox_poll_ms: u64,
    worker_dispatch_poll_ms: u64,
    worker_sweep_cron: String,
    worker_processing_lease_secs: i64,
}

fn parse_notification_and_worker_settings(
    vars: &HashMap<String, String>,
) -> Result<NotificationAndWorkerSettings, ConfigError> {
    Ok(NotificationAndWorkerSettings {
        smtp_host: get_opt(vars, "SMTP_HOST").unwrap_or("mailpit").to_owned(),
        smtp_port: parse_or_default::<u16>(vars, "SMTP_PORT", 1025)?,
        smtp_user: get_opt(vars, "SMTP_USER").map(ToOwned::to_owned),
        smtp_password: get_opt(vars, "SMTP_PASSWORD").map(ToOwned::to_owned),
        smtp_from: get_opt(vars, "SMTP_FROM")
            .unwrap_or("alertes@sunustock.sn")
            .to_owned(),
        smtp_use_tls: parse_or_default::<bool>(vars, "SMTP_USE_TLS", false)?,
        sms_provider: get_opt(vars, "SMS_PROVIDER")
            .unwrap_or("console")
            .to_ascii_lowercase(),
        sms_api_url: get_opt(vars, "SMS_API_URL")
            .unwrap_or("http://127.0.0.1:9001/sandbox/sms")
            .to_owned(),
        sms_api_key: get_opt(vars, "SMS_API_KEY").map(ToOwned::to_owned),
        sms_sender_id: get_opt(vars, "SMS_SENDER_ID")
            .unwrap_or("SunuStock")
            .to_owned(),
        twilio_account_sid: get_opt(vars, "TWILIO_ACCOUNT_SID").map(ToOwned::to_owned),
        twilio_auth_token: get_opt(vars, "TWILIO_AUTH_TOKEN").map(ToOwned::to_owned),
        twilio_from: get_opt(vars, "TWILIO_FROM").map(ToOwned::to_owned),
        twilio_base_url: get_opt(vars, "TWILIO_BASE_URL")
            .unwrap_or("https://api.twilio.com")
            .to_owned(),
        sms_daily_limit_per_recipient: parse_or_default::<u32>(
            vars,
            "SMS_DAILY_LIMIT_PER_RECIPIENT",
            20,
        )?,
        worker_outbox_poll_ms: parse_or_default::<u64>(vars, "WORKER_OUTBOX_POLL_MS", 500)?,
        worker_dispatch_poll_ms: parse_or_default::<u64>(vars, "WORKER_DISPATCH_POLL_MS", 1_000)?,
        worker_sweep_cron: get_opt(vars, "WORKER_SWEEP_CRON")
            .unwrap_or("0 0 7 * * *")
            .to_owned(),
        worker_processing_lease_secs: parse_or_default::<i64>(
            vars,
            "WORKER_PROCESSING_LEASE_SECS",
            60,
        )?,
    })
}

type ParsedJwtSettings = (String, String, Vec<(String, String)>, TokenSigningMode);

fn parse_jwt_settings(vars: &HashMap<String, String>) -> Result<ParsedJwtSettings, ConfigError> {
    let jwt_secret = get_required(vars, "JWT_SECRET")?;
    if jwt_secret.len() < 32 {
        return Err(ConfigError::InvalidValue {
            var: "JWT_SECRET",
            reason: "doit contenir au moins 32 caractères (256 bits)".to_owned(),
        });
    }

    let jwt_active_kid = get_opt(vars, "JWT_ACTIVE_KID").unwrap_or("k1").to_owned();
    validate_kid("JWT_ACTIVE_KID", &jwt_active_kid)?;

    let jwt_previous_keys = parse_jwt_previous_keys(vars, &jwt_active_kid)?;

    let token_signing_mode = match get_opt(vars, "TOKEN_SIGNING_MODE") {
        Some(v) => TokenSigningMode::parse(v)?,
        None => TokenSigningMode::Hs256,
    };

    Ok((
        jwt_secret,
        jwt_active_kid,
        jwt_previous_keys,
        token_signing_mode,
    ))
}

fn parse_tls_paths(
    vars: &HashMap<String, String>,
) -> Result<(Option<PathBuf>, Option<PathBuf>), ConfigError> {
    let tls_cert_path = get_opt(vars, "TLS_CERT_PATH").map(PathBuf::from);
    let tls_key_path = get_opt(vars, "TLS_KEY_PATH").map(PathBuf::from);
    match (&tls_cert_path, &tls_key_path) {
        (Some(_), None) => Err(ConfigError::InvalidValue {
            var: "TLS_KEY_PATH",
            reason: "TLS_KEY_PATH doit être défini lorsque TLS_CERT_PATH est renseigné".to_owned(),
        }),
        (None, Some(_)) => Err(ConfigError::InvalidValue {
            var: "TLS_CERT_PATH",
            reason: "TLS_CERT_PATH doit être défini lorsque TLS_KEY_PATH est renseigné".to_owned(),
        }),
        _ => Ok((tls_cert_path, tls_key_path)),
    }
}

fn validate_kid(var: &'static str, kid: &str) -> Result<(), ConfigError> {
    if kid.is_empty()
        || kid.len() > 32
        || !kid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(ConfigError::InvalidValue {
            var,
            reason: format!(
                "identifiant de clé '{kid}' invalide (attendu 1..=32 car. [A-Za-z0-9_-])"
            ),
        });
    }
    Ok(())
}

fn parse_jwt_previous_keys(
    vars: &HashMap<String, String>,
    active_kid: &str,
) -> Result<Vec<(String, String)>, ConfigError> {
    let Some(raw) = get_opt(vars, "JWT_PREVIOUS_KEYS") else {
        return Ok(Vec::new());
    };
    let mut seen = HashSet::new();
    seen.insert(active_kid.to_owned());
    let mut keys = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((kid_raw, secret_raw)) = entry.split_once(':') else {
            return Err(ConfigError::InvalidValue {
                var: "JWT_PREVIOUS_KEYS",
                reason: "format attendu 'kid1:secret1,kid2:secret2'".to_owned(),
            });
        };
        let kid = kid_raw.trim();
        let secret = secret_raw.trim();
        validate_kid("JWT_PREVIOUS_KEYS", kid)?;
        if secret.len() < 32 {
            return Err(ConfigError::InvalidValue {
                var: "JWT_PREVIOUS_KEYS",
                reason: format!("le secret pour kid '{kid}' doit contenir au moins 32 octets"),
            });
        }
        if !seen.insert(kid.to_owned()) {
            return Err(ConfigError::InvalidValue {
                var: "JWT_PREVIOUS_KEYS",
                reason: format!("identifiant kid '{kid}' dupliqué dans le trousseau JWT"),
            });
        }
        keys.push((kid.to_owned(), secret.to_owned()));
    }
    Ok(keys)
}

fn get_opt<'a>(vars: &'a HashMap<String, String>, key: &'static str) -> Option<&'a str> {
    vars.get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn get_required(vars: &HashMap<String, String>, key: &'static str) -> Result<String, ConfigError> {
    get_opt(vars, key)
        .map(ToOwned::to_owned)
        .ok_or(ConfigError::MissingVar(key))
}

fn parse_or_default<T>(
    vars: &HashMap<String, String>,
    key: &'static str,
    default: T,
) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
{
    match get_opt(vars, key) {
        Some(raw) => raw.parse::<T>().map_err(|_| ConfigError::InvalidValue {
            var: key,
            reason: format!("impossible de convertir '{raw}'"),
        }),
        None => Ok(default),
    }
}

fn parse_bool_or_default(
    vars: &HashMap<String, String>,
    key: &'static str,
    default: bool,
) -> Result<bool, ConfigError> {
    match get_opt(vars, key) {
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "oui" => Ok(true),
            "false" | "0" | "no" | "non" => Ok(false),
            _ => Err(ConfigError::InvalidValue {
                var: key,
                reason: format!("booléen invalide '{raw}' (attendu : true/false ou 1/0)"),
            }),
        },
        None => Ok(default),
    }
}

fn parse_openapi_settings(
    vars: &HashMap<String, String>,
    app_env: AppEnv,
) -> Result<(bool, Option<String>), ConfigError> {
    let default_enabled = app_env != AppEnv::Production;
    let enabled = parse_bool_or_default(vars, "OPENAPI_ENABLED", default_enabled)?;

    let server_url = match get_opt(vars, "OPENAPI_SERVER_URL") {
        Some(raw) => {
            if (!raw.starts_with("http://") && !raw.starts_with("https://"))
                || raw.chars().any(char::is_whitespace)
            {
                return Err(ConfigError::InvalidValue {
                    var: "OPENAPI_SERVER_URL",
                    reason: format!(
                        "URL serveur OpenAPI invalide '{raw}' (doit commencer par http:// ou https:// sans espace)"
                    ),
                });
            }
            Some(raw.to_owned())
        }
        None => None,
    };

    Ok((enabled, server_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_vars() -> HashMap<String, String> {
        HashMap::from([
            (
                "DATABASE_URL".to_owned(),
                "postgres://sunustock:secret@localhost:5432/sunustock".to_owned(),
            ),
            (
                "JWT_SECRET".to_owned(),
                "sunustock-dev-secret-key-at-least-32-chars".to_owned(),
            ),
        ])
    }

    #[test]
    fn loads_valid_config_with_defaults() -> Result<(), ConfigError> {
        let cfg = AppConfig::from_map(&valid_vars())?;
        assert_eq!(cfg.app_env, AppEnv::Development);
        assert_eq!(cfg.app_port, 8080);
        assert_eq!(cfg.log_format, LogFormat::Json);
        assert_eq!(cfg.smtp_host, "mailpit");
        assert_eq!(cfg.socket_addr().port(), 8080);
        Ok(())
    }

    #[test]
    fn loads_custom_env_and_pretty_log_format() -> Result<(), ConfigError> {
        let mut vars = valid_vars();
        vars.insert("APP_ENV".to_owned(), "production".to_owned());
        vars.insert("APP_HOST".to_owned(), "127.0.0.1".to_owned());
        vars.insert("APP_PORT".to_owned(), "9090".to_owned());
        vars.insert("LOG_FORMAT".to_owned(), "pretty".to_owned());

        let cfg = AppConfig::from_map(&vars)?;
        assert_eq!(cfg.app_env, AppEnv::Production);
        assert_eq!(cfg.log_format, LogFormat::Pretty);
        assert_eq!(cfg.socket_addr().to_string(), "127.0.0.1:9090");
        Ok(())
    }

    #[test]
    fn rejects_missing_or_invalid_values() {
        let empty = HashMap::new();
        assert_eq!(
            AppConfig::from_map(&empty),
            Err(ConfigError::MissingVar("DATABASE_URL"))
        );

        let mut short_secret = valid_vars();
        short_secret.insert("JWT_SECRET".to_owned(), "too-short".to_owned());
        assert!(matches!(
            AppConfig::from_map(&short_secret),
            Err(ConfigError::InvalidValue {
                var: "JWT_SECRET",
                ..
            })
        ));

        let mut bad_db = valid_vars();
        bad_db.insert("DATABASE_URL".to_owned(), "mysql://localhost/db".to_owned());
        assert!(matches!(
            AppConfig::from_map(&bad_db),
            Err(ConfigError::InvalidValue {
                var: "DATABASE_URL",
                ..
            })
        ));

        let mut zero_port = valid_vars();
        zero_port.insert("APP_PORT".to_owned(), "0".to_owned());
        assert!(matches!(
            AppConfig::from_map(&zero_port),
            Err(ConfigError::InvalidValue {
                var: "APP_PORT",
                ..
            })
        ));

        let mut bad_env = valid_vars();
        bad_env.insert("APP_ENV".to_owned(), "staging-unknown".to_owned());
        assert!(matches!(
            AppConfig::from_map(&bad_env),
            Err(ConfigError::InvalidValue { var: "APP_ENV", .. })
        ));

        let mut bad_fmt = valid_vars();
        bad_fmt.insert("LOG_FORMAT".to_owned(), "xml".to_owned());
        assert!(matches!(
            AppConfig::from_map(&bad_fmt),
            Err(ConfigError::InvalidValue {
                var: "LOG_FORMAT",
                ..
            })
        ));
    }

    #[test]
    fn loads_jwt_keyring_tls_paths_and_redacts_secrets_in_debug() -> Result<(), ConfigError> {
        let mut vars = valid_vars();
        vars.insert("JWT_ACTIVE_KID".to_owned(), "k2-2026".to_owned());
        vars.insert(
            "JWT_PREVIOUS_KEYS".to_owned(),
            "k1-2025:previous-secret-key-at-least-32-chars-ok".to_owned(),
        );
        vars.insert(
            "TOKEN_SIGNING_MODE".to_owned(),
            "ml-dsa-65-experimental".to_owned(),
        );
        vars.insert("TLS_CERT_PATH".to_owned(), "/etc/tls/server.crt".to_owned());
        vars.insert("TLS_KEY_PATH".to_owned(), "/etc/tls/server.key".to_owned());

        let cfg = AppConfig::from_map(&vars)?;
        assert_eq!(cfg.jwt_active_kid, "k2-2026");
        assert_eq!(cfg.jwt_keyring().len(), 2);
        assert_eq!(cfg.jwt_keyring()[0].0, "k2-2026");
        assert_eq!(cfg.jwt_keyring()[1].0, "k1-2025");
        assert_eq!(
            cfg.token_signing_mode,
            TokenSigningMode::MlDsa65Experimental
        );
        assert_eq!(
            cfg.tls_cert_path.as_deref(),
            Some(std::path::Path::new("/etc/tls/server.crt"))
        );
        assert_eq!(
            cfg.tls_key_path.as_deref(),
            Some(std::path::Path::new("/etc/tls/server.key"))
        );

        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("sunustock-dev-secret-key-at-least-32-chars"));
        assert!(!dbg.contains("previous-secret-key-at-least-32-chars-ok"));
        assert!(!dbg.contains("postgres://sunustock:secret"));
        assert!(dbg.contains("[REDACTED]"));
        Ok(())
    }

    #[test]
    fn rejects_invalid_jwt_keyring_and_partial_tls_config() {
        let mut dup_kid = valid_vars();
        dup_kid.insert("JWT_ACTIVE_KID".to_owned(), "k1".to_owned());
        dup_kid.insert(
            "JWT_PREVIOUS_KEYS".to_owned(),
            "k1:duplicate-secret-key-at-least-32-chars".to_owned(),
        );
        assert!(matches!(
            AppConfig::from_map(&dup_kid),
            Err(ConfigError::InvalidValue {
                var: "JWT_PREVIOUS_KEYS",
                ..
            })
        ));

        let mut short_prev = valid_vars();
        short_prev.insert("JWT_PREVIOUS_KEYS".to_owned(), "k0:too-short".to_owned());
        assert!(matches!(
            AppConfig::from_map(&short_prev),
            Err(ConfigError::InvalidValue {
                var: "JWT_PREVIOUS_KEYS",
                ..
            })
        ));

        let mut bad_mode = valid_vars();
        bad_mode.insert("TOKEN_SIGNING_MODE".to_owned(), "rsa-1024".to_owned());
        assert!(matches!(
            AppConfig::from_map(&bad_mode),
            Err(ConfigError::InvalidValue {
                var: "TOKEN_SIGNING_MODE",
                ..
            })
        ));

        let mut half_tls = valid_vars();
        half_tls.insert("TLS_CERT_PATH".to_owned(), "/etc/tls/cert.pem".to_owned());
        assert!(matches!(
            AppConfig::from_map(&half_tls),
            Err(ConfigError::InvalidValue {
                var: "TLS_KEY_PATH",
                ..
            })
        ));
    }

    #[test]
    fn wave_config_defaults_to_mock_requires_explicit_url_in_sandbox_and_rejects_prod_key()
    -> Result<(), ConfigError> {
        // 1. Défaut sûr : mock, aucune URL sandbox inventée
        let cfg = AppConfig::from_map(&valid_vars())?;
        assert_eq!(cfg.wave_gateway_mode, WaveGatewayMode::Mock);
        assert!(cfg.wave_api_url.is_none());

        // 2. Mode sandbox sans WAVE_API_URL -> refus explicite
        let mut sbx_missing = valid_vars();
        sbx_missing.insert("WAVE_GATEWAY_MODE".to_owned(), "sandbox".to_owned());
        assert_eq!(
            AppConfig::from_map(&sbx_missing),
            Err(ConfigError::MissingVar("WAVE_API_URL"))
        );

        // 3. Clé de type "prod" hors production -> refus au démarrage (Amendement 2)
        let mut prod_key_dev = valid_vars();
        prod_key_dev.insert(
            "WAVE_API_KEY".to_owned(),
            "wave_sn_prod_secret_key_do_not_use_in_dev".to_owned(),
        );
        assert!(matches!(
            AppConfig::from_map(&prod_key_dev),
            Err(ConfigError::InvalidValue {
                var: "WAVE_API_KEY",
                ..
            })
        ));

        // 4. Mode sandbox complet avec URL explicite -> OK et secrets rédigés dans Debug
        let mut sbx_ok = valid_vars();
        sbx_ok.insert("WAVE_GATEWAY_MODE".to_owned(), "sandbox".to_owned());
        sbx_ok.insert("WAVE_API_URL".to_owned(), "https://api.wave.com".to_owned());
        sbx_ok.insert(
            "WAVE_API_KEY".to_owned(),
            "wave_sandbox_test_key_123456".to_owned(),
        );
        sbx_ok.insert(
            "WAVE_WEBHOOK_SECRET".to_owned(),
            "wave_webhook_hmac_test_secret_123456".to_owned(),
        );
        let sbx_cfg = AppConfig::from_map(&sbx_ok)?;
        assert_eq!(sbx_cfg.wave_gateway_mode, WaveGatewayMode::Sandbox);
        assert_eq!(
            sbx_cfg.wave_api_url.as_deref(),
            Some("https://api.wave.com")
        );
        let dbg = format!("{sbx_cfg:?}");
        assert!(!dbg.contains("wave_sandbox_test_key_123456"));
        assert!(!dbg.contains("wave_webhook_hmac_test_secret_123456"));
        Ok(())
    }

    #[test]
    fn openapi_settings_default_by_env_and_validate_server_url() -> Result<(), ConfigError> {
        let dev_cfg = AppConfig::from_map(&valid_vars())?;
        assert!(dev_cfg.openapi_enabled);
        assert!(dev_cfg.openapi_server_url.is_none());

        let mut prod_vars = valid_vars();
        prod_vars.insert("APP_ENV".to_owned(), "production".to_owned());
        let prod_cfg = AppConfig::from_map(&prod_vars)?;
        assert!(!prod_cfg.openapi_enabled);

        prod_vars.insert("OPENAPI_ENABLED".to_owned(), "true".to_owned());
        prod_vars.insert(
            "OPENAPI_SERVER_URL".to_owned(),
            "https://demo-api.exemple.sn".to_owned(),
        );
        let demo_cfg = AppConfig::from_map(&prod_vars)?;
        assert!(demo_cfg.openapi_enabled);
        assert_eq!(
            demo_cfg.openapi_server_url.as_deref(),
            Some("https://demo-api.exemple.sn")
        );

        let mut bad_bool = valid_vars();
        bad_bool.insert("OPENAPI_ENABLED".to_owned(), "maybe".to_owned());
        assert!(matches!(
            AppConfig::from_map(&bad_bool),
            Err(ConfigError::InvalidValue {
                var: "OPENAPI_ENABLED",
                ..
            })
        ));

        let mut bad_url = valid_vars();
        bad_url.insert(
            "OPENAPI_SERVER_URL".to_owned(),
            "ftp://invalid.sn".to_owned(),
        );
        assert!(matches!(
            AppConfig::from_map(&bad_url),
            Err(ConfigError::InvalidValue {
                var: "OPENAPI_SERVER_URL",
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn cookie_secure_and_refresh_grace_settings_validate_strictly() -> Result<(), ConfigError> {
        // Défauts développement
        let dev_cfg = AppConfig::from_map(&valid_vars())?;
        assert!(!dev_cfg.cookie_secure);
        assert_eq!(dev_cfg.auth_refresh_grace_seconds, 15);
        assert!(dev_cfg.frontend_dist_dir.is_none());

        // Surcharge dev COOKIE_SECURE=true + bornes 10..=30
        let mut dev_override = valid_vars();
        dev_override.insert("COOKIE_SECURE".to_owned(), "true".to_owned());
        dev_override.insert("AUTH_REFRESH_GRACE_SECONDS".to_owned(), "10".to_owned());
        dev_override.insert("FRONTEND_DIST_DIR".to_owned(), "/app/dist".to_owned());
        let ov_cfg = AppConfig::from_map(&dev_override)?;
        assert!(ov_cfg.cookie_secure);
        assert_eq!(ov_cfg.auth_refresh_grace_seconds, 10);
        assert_eq!(
            ov_cfg.frontend_dist_dir.as_deref(),
            Some(std::path::Path::new("/app/dist"))
        );

        dev_override.insert("AUTH_REFRESH_GRACE_SECONDS".to_owned(), "30".to_owned());
        let ov_max = AppConfig::from_map(&dev_override)?;
        assert_eq!(ov_max.auth_refresh_grace_seconds, 30);

        // Défaut production = COOKIE_SECURE=true ; COOKIE_SECURE=false refusé en prod
        let mut prod_vars = valid_vars();
        prod_vars.insert("APP_ENV".to_owned(), "production".to_owned());
        let prod_cfg = AppConfig::from_map(&prod_vars)?;
        assert!(prod_cfg.cookie_secure);

        prod_vars.insert("COOKIE_SECURE".to_owned(), "false".to_owned());
        assert!(matches!(
            AppConfig::from_map(&prod_vars),
            Err(ConfigError::InvalidValue {
                var: "COOKIE_SECURE",
                ..
            })
        ));

        // Hors bornes 10..=30 -> InvalidValue
        for invalid in ["0", "9", "31"] {
            let mut bad_grace = valid_vars();
            bad_grace.insert("AUTH_REFRESH_GRACE_SECONDS".to_owned(), invalid.to_owned());
            assert!(matches!(
                AppConfig::from_map(&bad_grace),
                Err(ConfigError::InvalidValue {
                    var: "AUTH_REFRESH_GRACE_SECONDS",
                    ..
                })
            ));
        }
        Ok(())
    }
}
