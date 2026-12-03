//! Configuration applicative fortement typée, chargée depuis les variables d'environnement.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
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

/// Configuration globale de `SunuStock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    /// Environnement d'exécution.
    pub app_env: AppEnv,
    /// Adresse IP d'écoute HTTP.
    pub app_host: IpAddr,
    /// Port TCP d'écoute HTTP.
    pub app_port: u16,
    /// Chaîne de connexion PostgreSQL.
    pub database_url: String,
    /// Nombre maximal de connexions dans le pool `SQLx`.
    pub database_max_connections: u32,
    /// Secret de signature JWT (minimum 32 caractères).
    pub jwt_secret: String,
    /// Durée de vie du jeton d'accès en secondes.
    pub jwt_access_ttl_seconds: u64,
    /// Durée de vie du jeton de rafraîchissement en secondes.
    pub jwt_refresh_ttl_seconds: u64,
    /// Filtre `tracing` (ex. `info,sunustock_api=debug`).
    pub rust_log: String,
    /// Format des logs (`json` par défaut).
    pub log_format: LogFormat,
    /// Hôte SMTP pour les alertes email (ex. `mailpit` en dev).
    pub smtp_host: String,
    /// Port SMTP.
    pub smtp_port: u16,
    /// Fournisseur SMS configuré (ex. `sandbox`).
    pub sms_provider: String,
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

        let jwt_secret = get_required(vars, "JWT_SECRET")?;
        if jwt_secret.len() < 32 {
            return Err(ConfigError::InvalidValue {
                var: "JWT_SECRET",
                reason: "doit contenir au moins 32 caractères".to_owned(),
            });
        }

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

        let smtp_host = get_opt(vars, "SMTP_HOST").unwrap_or("mailpit").to_owned();
        let smtp_port = parse_or_default::<u16>(vars, "SMTP_PORT", 1025)?;
        let sms_provider = get_opt(vars, "SMS_PROVIDER")
            .unwrap_or("sandbox")
            .to_owned();
        let wave_base_url = get_opt(vars, "WAVE_BASE_URL")
            .unwrap_or("https://sandbox.wave.com")
            .to_owned();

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

        let media_root = PathBuf::from(get_opt(vars, "MEDIA_ROOT").unwrap_or("./storage/media"));

        Ok(Self {
            app_env,
            app_host,
            app_port,
            database_url,
            database_max_connections,
            jwt_secret,
            jwt_access_ttl_seconds,
            jwt_refresh_ttl_seconds,
            rust_log,
            log_format,
            smtp_host,
            smtp_port,
            sms_provider,
            wave_base_url,
            cors_allowed_origins,
            auth_rate_limit_per_second,
            auth_rate_limit_burst,
            media_root,
        })
    }

    /// Retourne l'adresse socket complète (`host:port`) d'écoute HTTP.
    #[must_use]
    pub const fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.app_host, self.app_port)
    }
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
}
