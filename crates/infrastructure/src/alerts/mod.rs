//! Adaptateurs PostgreSQL, SMTP (`lettre`) et SMS (`Twilio`, `SendFlash`, `Console`)
//! pour le module **Alertes automatiques & Notifications** (`P10`).

pub mod email;
pub mod engine;
pub mod repos;
pub mod sms;

pub use email::{LettreEmailSender, SmtpEmailConfig};
pub use engine::{PgAlertEvaluationEngine, SweepHoldHook};
pub use repos::{
    PgAlertRepository, PgAlertRuleRepository, PgNotificationOutboxRepository, PgRecipientResolver,
};
pub use sms::{
    ConsoleSmsSender, SendFlashSmsSender, TwilioSmsSender, build_sms_sender_from_config,
};
