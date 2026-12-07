//! Adaptateurs SMS (`Console`, `Twilio` référence, `SendFlash` sandbox) conformes à `SmsSender`.
//!
//! - Tous les secrets (`TWILIO_AUTH_TOKEN`, `SMS_API_KEY`) sont chargés exclusivement par
//!   variables d'environnement, masqués dans `Debug` et **jamais journalisés**.
//! - Tous les numéros destinataires sont validés E.164 (`+221...`) par `PhoneNumberE164`.

use crate::config::AppConfig;
use serde_json::json;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use sunustock_application::{AppError, SmsMessage, SmsSender};
use sunustock_domain::{BoxFuture, PhoneNumberE164};

/// Timeout HTTP strict pour les appels SMS sortants (10 secondes).
const SMS_HTTP_TIMEOUT_SECS: u64 = 10;

/// Adaptateur SMS console / mémoire pour le développement local et les tests sans tiers réseau.
#[derive(Debug, Default)]
pub struct ConsoleSmsSender {
    recorded: Mutex<Vec<SmsMessage>>,
}

impl ConsoleSmsSender {
    /// Crée un adaptateur console enregistrant aussi les messages envoyés (inspectable en test).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Retourne une copie des SMS journalisés par cette instance.
    #[must_use]
    pub fn recorded_messages(&self) -> Vec<SmsMessage> {
        self.recorded
            .lock()
            .map_or_else(|_| Vec::new(), |g| g.clone())
    }
}

impl SmsSender for ConsoleSmsSender {
    fn provider_name(&self) -> &'static str {
        "console"
    }

    fn send(&self, message: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let msg = message.clone();
        Box::pin(async move {
            tracing::info!(
                provider = "console",
                recipient = %mask_phone(msg.to.as_str()),
                body_len = msg.body.len(),
                idempotency_key = msg.idempotency_key.as_deref().unwrap_or(""),
                "SMS (adaptateur console) simulé avec succès"
            );
            if let Ok(mut guard) = self.recorded.lock() {
                guard.push(msg);
            }
            Ok(())
        })
    }
}

/// Adaptateur SMS de référence pour l'API REST **Twilio** (sandbox & production).
///
/// Endpoint officiel : `POST {base_url}/2010-04-01/Accounts/{AccountSid}/Messages.json`
/// Authentification : HTTP Basic (`AccountSid` / `AuthToken`), corps `application/x-www-form-urlencoded`.
#[derive(Clone)]
pub struct TwilioSmsSender {
    client: reqwest::Client,
    base_url: String,
    account_sid: String,
    auth_token: String,
    from: String,
}

impl fmt::Debug for TwilioSmsSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TwilioSmsSender")
            .field("base_url", &self.base_url)
            .field("account_sid", &"[REDACTED]")
            .field("auth_token", &"[REDACTED]")
            .field("from", &self.from)
            .finish_non_exhaustive()
    }
}

impl TwilioSmsSender {
    /// Construit l'adaptateur Twilio avec validation de la configuration et timeouts stricts.
    pub fn new(
        base_url: impl Into<String>,
        account_sid: impl Into<String>,
        auth_token: impl Into<String>,
        from: impl Into<String>,
    ) -> Result<Self, AppError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        let account_sid = account_sid.into().trim().to_owned();
        let auth_token = auth_token.into().trim().to_owned();
        let from = from.into().trim().to_owned();

        if account_sid.is_empty() || auth_token.is_empty() || from.is_empty() {
            return Err(AppError::Internal(
                "configuration Twilio incomplète (TWILIO_ACCOUNT_SID, TWILIO_AUTH_TOKEN, TWILIO_FROM requis)"
                    .to_owned(),
            ));
        }
        // Valide que l'expéditeur est soit un E.164 valide, soit un Sender ID alphanumérique
        if from.starts_with('+') {
            let _ = PhoneNumberE164::parse(&from)
                .map_err(|err| AppError::Internal(format!("TWILIO_FROM invalide: {err}")))?;
        }

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(SMS_HTTP_TIMEOUT_SECS))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|err| AppError::Internal(format!("client HTTP Twilio: {err}")))?;

        Ok(Self {
            client,
            base_url,
            account_sid,
            auth_token,
            from,
        })
    }
}

impl SmsSender for TwilioSmsSender {
    fn provider_name(&self) -> &'static str {
        "twilio"
    }

    fn send(&self, message: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let client = self.client.clone();
        let url = format!(
            "{}/2010-04-01/Accounts/{}/Messages.json",
            self.base_url, self.account_sid
        );
        let account_sid = self.account_sid.clone();
        let auth_token = self.auth_token.clone();
        let from = self.from.clone();
        let to = message.to.as_str().to_owned();
        let body = message.body.clone();
        let idem_key = message.idempotency_key.clone();

        Box::pin(async move {
            let mut req = client
                .post(&url)
                .basic_auth(&account_sid, Some(&auth_token))
                .form(&[
                    ("To", to.as_str()),
                    ("From", from.as_str()),
                    ("Body", body.as_str()),
                ]);
            if let Some(ref key) = idem_key {
                req = req.header("Idempotency-Key", key);
            }

            let resp = req
                .send()
                .await
                .map_err(|err| AppError::Internal(format!("appel HTTP Twilio échoué: {err}")))?;
            let status = resp.status();
            if status.is_success() {
                tracing::info!(
                    provider = "twilio",
                    recipient = %mask_phone(&to),
                    status = status.as_u16(),
                    "SMS envoyé via Twilio"
                );
                Ok(())
            } else {
                // Ne loggue jamais de jetons ni de corps sensible d'authentification
                Err(AppError::Internal(format!(
                    "Twilio a retourné le statut HTTP {}",
                    status.as_u16()
                )))
            }
        })
    }
}

/// Adaptateur SMS **`SendFlash`** (sandbox / passerelle locale Sénégal).
///
/// **AVERTISSEMENT (Amendement 9)** : format non vérifié, à valider sur la documentation
/// officielle `SendFlash` avant toute mise en production ; [`TwilioSmsSender`] reste la
/// référence officielle.
#[derive(Clone)]
pub struct SendFlashSmsSender {
    client: reqwest::Client,
    api_url: String,
    api_key: String,
    sender_id: String,
}

impl fmt::Debug for SendFlashSmsSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendFlashSmsSender")
            .field("api_url", &self.api_url)
            .field("api_key", &"[REDACTED]")
            .field("sender_id", &self.sender_id)
            .finish_non_exhaustive()
    }
}

impl SendFlashSmsSender {
    /// Construit l'adaptateur `SendFlash` (**format non vérifié, à valider sur la documentation officielle**).
    pub fn new(
        api_url: impl Into<String>,
        api_key: impl Into<String>,
        sender_id: impl Into<String>,
    ) -> Result<Self, AppError> {
        let api_url = api_url.into().trim().to_owned();
        let api_key = api_key.into().trim().to_owned();
        let sender_id = sender_id.into().trim().to_owned();

        if api_url.is_empty() || api_key.is_empty() || sender_id.is_empty() {
            return Err(AppError::Internal(
                "configuration SendFlash incomplète (SMS_API_URL, SMS_API_KEY, SMS_SENDER_ID requis)"
                    .to_owned(),
            ));
        }

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(SMS_HTTP_TIMEOUT_SECS))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|err| AppError::Internal(format!("client HTTP SendFlash: {err}")))?;

        Ok(Self {
            client,
            api_url,
            api_key,
            sender_id,
        })
    }
}

impl SmsSender for SendFlashSmsSender {
    fn provider_name(&self) -> &'static str {
        "sendflash"
    }

    fn send(&self, message: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let client = self.client.clone();
        let api_url = self.api_url.clone();
        let api_key = self.api_key.clone();
        let sender_id = self.sender_id.clone();
        let to = message.to.as_str().to_owned();
        let body = message.body.clone();
        let idem_key = message.idempotency_key.clone();

        Box::pin(async move {
            // Format JSON standard (format non vérifié, à valider sur la documentation officielle SendFlash)
            let payload = json!({
                "to": to,
                "from": sender_id,
                "message": body,
            });
            let mut req = client.post(&api_url).bearer_auth(&api_key).json(&payload);
            if let Some(ref key) = idem_key {
                req = req.header("Idempotency-Key", key);
            }

            let resp = req
                .send()
                .await
                .map_err(|err| AppError::Internal(format!("appel HTTP SendFlash échoué: {err}")))?;
            let status = resp.status();
            if status.is_success() {
                tracing::info!(
                    provider = "sendflash",
                    recipient = %mask_phone(&to),
                    status = status.as_u16(),
                    "SMS envoyé via SendFlash"
                );
                Ok(())
            } else {
                Err(AppError::Internal(format!(
                    "SendFlash a retourné le statut HTTP {}",
                    status.as_u16()
                )))
            }
        })
    }
}

/// Construit l'adaptateur [`SmsSender`] à partir de [`AppConfig`].
pub fn build_sms_sender_from_config(config: &AppConfig) -> Result<Arc<dyn SmsSender>, AppError> {
    match config.sms_provider.as_str() {
        "twilio" => {
            let sid = config.twilio_account_sid.as_deref().unwrap_or_default();
            let token = config.twilio_auth_token.as_deref().unwrap_or_default();
            let from = config
                .twilio_from
                .as_deref()
                .unwrap_or(&config.sms_sender_id);
            Ok(Arc::new(TwilioSmsSender::new(
                &config.twilio_base_url,
                sid,
                token,
                from,
            )?))
        }
        "sendflash" => {
            let key = config.sms_api_key.as_deref().unwrap_or_default();
            Ok(Arc::new(SendFlashSmsSender::new(
                &config.sms_api_url,
                key,
                &config.sms_sender_id,
            )?))
        }
        // "console" | "sandbox" (défaut sécurisé sans appel réseau externe)
        _ => Ok(Arc::new(ConsoleSmsSender::new())),
    }
}

fn mask_phone(phone: &str) -> String {
    if phone.len() <= 6 {
        return "[REDACTED]".to_owned();
    }
    let prefix = &phone[..4];
    let suffix = &phone[phone.len() - 2..];
    format!("{prefix}*****{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sms_senders_redact_secrets_in_debug() -> Result<(), AppError> {
        let twilio = TwilioSmsSender::new(
            "http://127.0.0.1:9999",
            "AC_TEST_SID_SECRET",
            "SUPER_SECRET_TOKEN_99",
            "+221771001001",
        )?;
        let dbg_t = format!("{twilio:?}");
        assert!(!dbg_t.contains("SUPER_SECRET_TOKEN_99"));
        assert!(!dbg_t.contains("AC_TEST_SID_SECRET"));
        assert!(dbg_t.contains("[REDACTED]"));

        let sf = SendFlashSmsSender::new(
            "http://127.0.0.1:9999/sms",
            "SENDFLASH_SECRET_KEY_99",
            "SunuStock",
        )?;
        let dbg_s = format!("{sf:?}");
        assert!(!dbg_s.contains("SENDFLASH_SECRET_KEY_99"));
        assert!(dbg_s.contains("[REDACTED]"));

        assert_eq!(mask_phone("+221771001002"), "+221*****02");
        assert_eq!(mask_phone("12345"), "[REDACTED]");

        // Validation configuration Twilio & SendFlash
        assert!(TwilioSmsSender::new("http://127.0.0.1", "", "tok", "+221771001001").is_err());
        assert!(TwilioSmsSender::new("http://127.0.0.1", "AC1", "tok", "+12").is_err());
        assert!(SendFlashSmsSender::new("", "key", "SunuStock").is_err());
        Ok(())
    }

    #[tokio::test]
    async fn console_sms_records_and_factory_selects_provider() -> Result<(), AppError> {
        let console = ConsoleSmsSender::new();
        assert_eq!(console.provider_name(), "console");
        console
            .send(&SmsMessage {
                to: PhoneNumberE164::parse("+221771234567")
                    .map_err(|e| AppError::Internal(e.to_string()))?,
                body: "Alerte stock test".to_owned(),
                idempotency_key: Some("idem-1".to_owned()),
            })
            .await?;
        assert_eq!(console.recorded_messages().len(), 1);

        let mut vars = std::collections::HashMap::new();
        vars.insert(
            "DATABASE_URL".to_owned(),
            "postgres://u:p@127.0.0.1:5432/db".to_owned(),
        );
        vars.insert(
            "JWT_SECRET".to_owned(),
            "sunustock-unit-test-secret-key-at-least-32-chars".to_owned(),
        );

        vars.insert("SMS_PROVIDER".to_owned(), "console".to_owned());
        let cfg_console =
            AppConfig::from_map(&vars).map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(
            build_sms_sender_from_config(&cfg_console)?.provider_name(),
            "console"
        );

        vars.insert("SMS_PROVIDER".to_owned(), "twilio".to_owned());
        vars.insert("TWILIO_ACCOUNT_SID".to_owned(), "AC_UNIT_1".to_owned());
        vars.insert("TWILIO_AUTH_TOKEN".to_owned(), "TOK_UNIT_1".to_owned());
        vars.insert("TWILIO_FROM".to_owned(), "+221771001001".to_owned());
        let cfg_twilio =
            AppConfig::from_map(&vars).map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(
            build_sms_sender_from_config(&cfg_twilio)?.provider_name(),
            "twilio"
        );

        vars.insert("SMS_PROVIDER".to_owned(), "sendflash".to_owned());
        vars.insert("SMS_API_KEY".to_owned(), "SF_UNIT_KEY".to_owned());
        let cfg_sf = AppConfig::from_map(&vars).map_err(|e| AppError::Internal(e.to_string()))?;
        assert_eq!(
            build_sms_sender_from_config(&cfg_sf)?.provider_name(),
            "sendflash"
        );
        Ok(())
    }
}
