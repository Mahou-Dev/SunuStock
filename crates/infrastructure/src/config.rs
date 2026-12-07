//! Configuration applicative fortement typée, chargée depuis les variables d'environnement.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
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
    /// URL de base de l'API Wave Sandbox.
    pub wave_base_url: String,
    /// Origines CORS explicitement autorisées (séparées par virgules dans `CORS_ALLOWED_ORIGINS`).
    pub cors_allowed_origins: Vec<String>,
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

        let database_max_connections =
            parse_or_default::<u32>(vars, "DATABASE_MAX_CONNECTIONS", 10)?;
        if database_max_connections == 0 {
            return Err(ConfigError::InvalidValue {
                var: "DATABASE_MAX_CONNECTIONS",
                reason: "doit être >= 1".to_owned(),
            });
        }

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

        let wave_base_url = get_opt(vars, "WAVE_BASE_URL")
            .unwrap_or("https://sandbox.wave.com")
            .to_owned();

        let (cors_allowed_origins, auth_rate_limit_per_second, auth_rate_limit_burst) =
            parse_http_security_settings(vars)?;

        let media_root = PathBuf::from(get_opt(vars, "MEDIA_ROOT").unwrap_or("./storage/media"));
        let report_cfg = parse_report_settings(vars)?;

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
            wave_base_url,
            cors_allowed_origins,
            auth_rate_limit_per_second,
            auth_rate_limit_burst,
            media_root,
            company_profile: report_cfg.company_profile,
            report_max_pdf_rows: report_cfg.max_pdf_rows,
            report_max_xlsx_rows: report_cfg.max_xlsx_rows,
            report_max_concurrent: report_cfg.max_concurrent,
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

fn parse_http_security_settings(
    vars: &HashMap<String, String>,
) -> Result<(Vec<String>, u64, u32), ConfigError> {
    let cors_allowed_origins: Vec<String> = get_opt(vars, "CORS_ALLOWED_ORIGINS")
        .unwrap_or("http://localhost:8081")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();

    let auth_rate_limit_per_second =
        parse_or_default::<u64>(vars, "AUTH_RATE_LIMIT_PER_SECOND", 6)?;
    let auth_rate_limit_burst = parse_or_default::<u32>(vars, "AUTH_RATE_LIMIT_BURST", 10)?;
    if auth_rate_limit_per_second == 0 || auth_rate_limit_burst == 0 {
        return Err(ConfigError::InvalidValue {
            var: "AUTH_RATE_LIMIT_BURST",
            reason: "le débit et la rafale doivent être >= 1".to_owned(),
        });
    }

    Ok((
        cors_allowed_origins,
        auth_rate_limit_per_second,
        auth_rate_limit_burst,
    ))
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
}
