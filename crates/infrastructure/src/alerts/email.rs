//! Adaptateur SMTP asynchrone (`lettre` + `tokio1-rustls-tls`) pour Mailpit (dev) et SMTP TLS (prod).

use lettre::message::{Mailbox, MultiPart, SinglePart, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::fmt;
use std::time::Duration;
use sunustock_application::{AppError, EmailMessage, EmailSender};
use sunustock_domain::BoxFuture;

/// Configuration SMTP pour [`LettreEmailSender`].
#[derive(Clone)]
pub struct SmtpEmailConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
    pub use_tls: bool,
    pub timeout_secs: u64,
}

impl fmt::Debug for SmtpEmailConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpEmailConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username.as_deref().map(|_| "[SET]"))
            .field("password", &"[REDACTED]")
            .field("from", &self.from)
            .field("use_tls", &self.use_tls)
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

/// Adaptateur [`EmailSender`] basé sur `lettre` (multipart texte + HTML échappé).
#[derive(Clone)]
pub struct LettreEmailSender {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl LettreEmailSender {
    /// Construit l'adaptateur SMTP à partir de [`SmtpEmailConfig`].
    ///
    /// - En développement (Mailpit local sur `127.0.0.1:1025` ou `mailpit:1025`) : `use_tls = false`.
    /// - En production : `use_tls = true` active `STARTTLS` via `rustls` + authentification `Credentials`.
    pub fn new(config: &SmtpEmailConfig) -> Result<Self, AppError> {
        let from: Mailbox = config.from.parse().map_err(|err| {
            AppError::Internal(format!(
                "adresse SMTP_FROM invalide '{}': {err}",
                config.from
            ))
        })?;

        let mut builder = if config.use_tls {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host).map_err(|err| {
                AppError::Internal(format!("configuration STARTTLS SMTP invalide: {err}"))
            })?
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
        };

        builder = builder
            .port(config.port)
            .timeout(Some(Duration::from_secs(config.timeout_secs.max(1))));

        if let (Some(user), Some(pass)) = (&config.username, &config.password)
            && !user.is_empty()
            && !pass.is_empty()
        {
            builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
        }

        Ok(Self {
            transport: builder.build(),
            from,
        })
    }
}

impl EmailSender for LettreEmailSender {
    fn send(&self, message: &EmailMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let from = self.from.clone();
        let transport = self.transport.clone();
        let to_raw = message.to.as_str().to_owned();
        let subject = message.subject.clone();
        let text_body = message.text_body.clone();
        let html_body = message.html_body.clone();

        Box::pin(async move {
            let to: Mailbox = to_raw.parse().map_err(|err| AppError::Validation {
                field: "recipient",
                message: format!("adresse email destinataire invalide: {err}"),
            })?;

            let email = Message::builder()
                .from(from)
                .to(to)
                .subject(subject)
                .multipart(
                    MultiPart::alternative()
                        .singlepart(
                            SinglePart::builder()
                                .header(ContentType::TEXT_PLAIN)
                                .body(text_body),
                        )
                        .singlepart(
                            SinglePart::builder()
                                .header(ContentType::TEXT_HTML)
                                .body(html_body),
                        ),
                )
                .map_err(|err| AppError::Internal(format!("construction email MIME: {err}")))?;

            transport
                .send(email)
                .await
                .map_err(|err| AppError::Internal(format!("envoi SMTP échoué: {err}")))?;

            Ok(())
        })
    }
}
