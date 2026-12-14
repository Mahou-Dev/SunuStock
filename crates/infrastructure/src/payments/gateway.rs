//! Adaptateurs passerelle Mobile Money Wave (`MockGateway` et `WaveSandboxGateway`).
//!
//! # Avertissement contrat HTTP Wave (`FORMAT À VALIDER`)
//! La documentation publique Wave (`docs.wave.com`) expose une URL de base unique (`api.wave.com`)
//! et aucun domaine sandbox public autonome n'est vérifiable sans compte partenaire Wave Business.
//! Les endpoints `/v1/payout`, `/v1/payout/{id}`, `/v1/payouts?client_reference=...` ainsi que le
//! schéma de payload JSON de [`WaveSandboxGateway`] sont donc explicitement marqués
//! **`FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE`** avant toute
//! mise en production. En développement, démo et CI, [`MockGateway`] fournit une simulation
//! déterministe complète sans aucun mouvement financier réel (`simulated: true`).

use aws_lc_rs::{constant_time, hmac};
use chrono::{DateTime, Utc};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use sunustock_application::{
    AppError, GatewayInitiateRequest, GatewayInitiateResponse, GatewayPaymentStatus,
    GatewayPaymentStatusReport, PaymentGateway, PaymentGatewayError, VerifiedWaveWebhookEvent,
    WebhookVerificationError,
};
use sunustock_domain::{BoxFuture, PaymentId, PaymentReference};
use uuid::Uuid;

use crate::config::{AppConfig, WaveGatewayMode};

/// Signature d'aide publique générant un en-tête `Wave-Signature: t=<ts>,v1=<hex_hmac>`
/// conforme à la spécification Wave (`HMAC-SHA256(secret, timestamp_ascii || raw_body_bytes)`).
#[must_use]
pub fn compute_wave_signature_header(secret: &str, timestamp: i64, raw_body: &[u8]) -> String {
    let sig = compute_wave_hmac_hex(secret, &timestamp.to_string(), raw_body);
    format!("t={timestamp},v1={sig}")
}

/// Calcule le condensat hexadécimal `HMAC-SHA256(secret, timestamp_raw || raw_body)`.
#[must_use]
pub fn compute_wave_hmac_hex(secret: &str, timestamp_raw: &str, raw_body: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(timestamp_raw.as_bytes());
    ctx.update(raw_body);
    hex::encode(ctx.sign().as_ref())
}

/// Vérifie cryptographiquement l'en-tête `Wave-Signature` (multi-`v1=`, comparaison temps constant,
/// tolérance anti-rejeu) **avant** tout parsing JSON, puis parse la charge utile Wave.
pub fn verify_wave_webhook_signature_and_parse(
    secret: &str,
    tolerance_secs: i64,
    signature_header: Option<&str>,
    raw_body: &[u8],
    now: DateTime<Utc>,
) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
    let header_raw = signature_header
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(WebhookVerificationError::MissingSignature)?;

    let mut timestamp_str: Option<&str> = None;
    let mut v1_signatures: Vec<&str> = Vec::new();

    for token in header_raw.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            return Err(WebhookVerificationError::InvalidSignature);
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "t" => {
                if timestamp_str.is_some() || val.is_empty() {
                    return Err(WebhookVerificationError::InvalidSignature);
                }
                timestamp_str = Some(val);
            }
            "v1" => {
                if val.is_empty() {
                    return Err(WebhookVerificationError::InvalidSignature);
                }
                v1_signatures.push(val);
            }
            _ => {
                // Ignore les versions futures (ex. v2=...) tant qu'un v1 valide est vérifié
            }
        }
    }

    let ts_raw = timestamp_str.ok_or(WebhookVerificationError::InvalidSignature)?;
    if v1_signatures.is_empty() {
        return Err(WebhookVerificationError::InvalidSignature);
    }
    let signature_timestamp: i64 = ts_raw
        .parse()
        .map_err(|_| WebhookVerificationError::InvalidSignature)?;

    // Fenêtre anti-rejeu temporelle (vérifiée avant tout accès DB ou JSON)
    let delta_seconds = (now.timestamp() - signature_timestamp).abs();
    if delta_seconds > tolerance_secs.max(1) {
        return Err(WebhookVerificationError::TimestampOutOfTolerance { delta_seconds });
    }

    // Calcul HMAC-SHA256 sur `timestamp_ascii || raw_body_bytes` (sans séparateur)
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(ts_raw.as_bytes());
    ctx.update(raw_body);
    let expected_tag = ctx.sign();

    // Accepte plusieurs `v1=` (rotation de secret Wave, Amendement 5 & 14) en temps constant
    let mut matched = false;
    for candidate_hex in v1_signatures {
        if let Ok(candidate_bytes) = hex::decode(candidate_hex)
            && constant_time::verify_slices_are_equal(expected_tag.as_ref(), &candidate_bytes)
                .is_ok()
        {
            matched = true;
        }
    }
    if !matched {
        return Err(WebhookVerificationError::InvalidSignature);
    }

    // Parsing JSON exécuté UNIQUEMENT après vérification réussie de la signature et de l'horodatage
    parse_verified_wave_webhook_payload(raw_body, signature_timestamp)
}

fn parse_verified_wave_webhook_payload(
    raw_body: &[u8],
    signature_timestamp: i64,
) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
    let payload_sha256 = hex::encode(Sha256::digest(raw_body));
    let root: Value = serde_json::from_slice(raw_body)
        .map_err(|err| WebhookVerificationError::MalformedPayload(err.to_string()))?;
    if !root.is_object() {
        return Err(WebhookVerificationError::MalformedPayload(
            "objet JSON attendu".to_owned(),
        ));
    }

    let event_id = root
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map_or_else(|| payload_sha256.clone(), ToOwned::to_owned);

    let data = root.get("data").filter(|v| v.is_object()).unwrap_or(&root);

    let raw_event_type = root
        .get("type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let raw_status = data
        .get("status")
        .or_else(|| root.get("status"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let error_msg = data
        .get("payout_error")
        .and_then(|e| e.get("error_message").or_else(|| e.get("error_code")))
        .and_then(Value::as_str)
        .or_else(|| data.get("error_message").and_then(Value::as_str))
        .or_else(|| data.get("failure_reason").and_then(Value::as_str))
        .or_else(|| root.get("error_message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let gateway_status = map_wave_status(raw_status, raw_event_type, error_msg)?;
    let event_type = raw_event_type.map_or_else(
        || format!("payout.{}", gateway_status.as_str()),
        ToOwned::to_owned,
    );

    let client_reference = data
        .get("client_reference")
        .or_else(|| root.get("client_reference"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| Uuid::parse_str(s).ok())
        .map(PaymentId::from_uuid);

    let is_nested_data = root.get("data").is_some_and(Value::is_object);
    let wave_reference = data
        .get("wave_reference")
        .or_else(|| data.get("payout_id"))
        .or_else(|| if is_nested_data { data.get("id") } else { None })
        .or_else(|| root.get("wave_reference"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 120)
        .map(ToOwned::to_owned);

    let currency = data
        .get("currency")
        .or_else(|| root.get("currency"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty());

    let amount_centimes = parse_optional_webhook_amount_centimes(data, &root)?;

    Ok(VerifiedWaveWebhookEvent {
        event_id,
        event_type,
        payload_sha256,
        signature_timestamp,
        client_reference,
        wave_reference,
        amount_centimes,
        currency,
        gateway_status,
    })
}

fn parse_optional_webhook_amount_centimes(
    data: &Value,
    root: &Value,
) -> Result<Option<i64>, WebhookVerificationError> {
    if let Some(centimes_val) = data
        .get("amount_centimes")
        .or_else(|| root.get("amount_centimes"))
    {
        let c = centimes_val.as_i64().ok_or_else(|| {
            WebhookVerificationError::MalformedPayload("amount_centimes invalide".to_owned())
        })?;
        return Ok(Some(c));
    }

    let fcfa_val = data
        .get("receive_amount")
        .or_else(|| data.get("amount"))
        .or_else(|| root.get("receive_amount"))
        .or_else(|| root.get("amount"));

    let Some(raw) = fcfa_val else {
        return Ok(None);
    };

    let fcfa: i64 = if let Some(s) = raw.as_str() {
        s.trim().parse::<i64>().map_err(|_| {
            WebhookVerificationError::MalformedPayload(format!(
                "montant Wave receive_amount invalide: '{s}'"
            ))
        })?
    } else if let Some(n) = raw.as_i64() {
        n
    } else {
        return Err(WebhookVerificationError::MalformedPayload(
            "montant Wave receive_amount non numérique".to_owned(),
        ));
    };

    let centimes = fcfa.checked_mul(100).ok_or_else(|| {
        WebhookVerificationError::MalformedPayload("dépassement montant Wave".to_owned())
    })?;
    Ok(Some(centimes))
}

fn map_wave_status(
    raw_status: Option<&str>,
    raw_event_type: Option<&str>,
    error_msg: Option<&str>,
) -> Result<GatewayPaymentStatus, WebhookVerificationError> {
    let status_lower = raw_status.map(str::to_ascii_lowercase);
    let event_lower = raw_event_type.map(str::to_ascii_lowercase);

    match status_lower.as_deref() {
        Some("succeeded" | "complete" | "completed") => Ok(GatewayPaymentStatus::Succeeded),
        Some("failed" | "reversed" | "cancelled") => Ok(GatewayPaymentStatus::Failed {
            reason: error_msg
                .unwrap_or("Échec du décaissement signalé par la passerelle Wave")
                .to_owned(),
        }),
        Some("processing" | "pending") => Ok(GatewayPaymentStatus::Processing),
        Some(other) => Err(WebhookVerificationError::MalformedPayload(format!(
            "statut Wave non reconnu: '{other}'"
        ))),
        None => match event_lower.as_deref() {
            Some("payout.succeeded" | "checkout.session.completed") => {
                Ok(GatewayPaymentStatus::Succeeded)
            }
            Some("payout.failed" | "payout.reversed") => Ok(GatewayPaymentStatus::Failed {
                reason: error_msg
                    .unwrap_or("Échec du décaissement signalé par la passerelle Wave")
                    .to_owned(),
            }),
            Some("payout.processing") => Ok(GatewayPaymentStatus::Processing),
            _ => Err(WebhookVerificationError::MalformedPayload(
                "champ status ou type d'événement Wave manquant".to_owned(),
            )),
        },
    }
}

// =============================================================================
// MockGateway — Simulation locale déterministe (mode par défaut sûr)
// =============================================================================

/// Comportement simulé de [`MockGateway`] pour développement, démos et tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockGatewayBehavior {
    /// Mode par défaut réaliste : retourne `processing` à l'initiation (confirmation via webhook ou réconciliation).
    DelayedProcessing,
    /// Confirmation immédiate `succeeded` dès l'initiation.
    ImmediateSuccess,
    /// Rejet déterministe 4xx de la passerelle.
    ImmediateFailure { code: String, message: String },
    /// Simule un timeout réseau (permet de tester la libération du bail et le retry idempotent).
    Timeout,
    /// Simule une indisponibilité 5xx.
    Unavailable,
}

#[derive(Debug, Clone)]
struct MockPaymentRecord {
    wave_reference: PaymentReference,
    amount_centimes: i64,
    status: GatewayPaymentStatus,
}

#[derive(Default)]
struct MockGatewayState {
    records: HashMap<PaymentId, MockPaymentRecord>,
    wave_refs: HashMap<String, PaymentId>,
    idempotency_keys: HashMap<Uuid, PaymentId>,
}

/// Passerelle simulée déterministe en mémoire (aucun appel réseau, aucun mouvement financier réel).
#[derive(Clone)]
pub struct MockGateway {
    webhook_secret: String,
    webhook_tolerance_secs: i64,
    behavior: Arc<RwLock<MockGatewayBehavior>>,
    state: Arc<RwLock<MockGatewayState>>,
    initiate_calls: Arc<AtomicUsize>,
}

impl fmt::Debug for MockGateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MockGateway")
            .field("webhook_secret", &"[REDACTED]")
            .field("webhook_tolerance_secs", &self.webhook_tolerance_secs)
            .finish_non_exhaustive()
    }
}

impl MockGateway {
    /// Crée un `MockGateway` en mode réaliste `DelayedProcessing`.
    #[must_use]
    pub fn new(webhook_secret: impl Into<String>, webhook_tolerance_secs: i64) -> Self {
        Self {
            webhook_secret: webhook_secret.into(),
            webhook_tolerance_secs: webhook_tolerance_secs.max(1),
            behavior: Arc::new(RwLock::new(MockGatewayBehavior::DelayedProcessing)),
            state: Arc::new(RwLock::new(MockGatewayState::default())),
            initiate_calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Change dynamiquement le comportement simulé (tests de timeout, échec, succès immédiat).
    pub fn set_behavior(&self, next: MockGatewayBehavior) {
        if let Ok(mut guard) = self.behavior.write() {
            *guard = next;
        }
    }

    /// Met à jour le statut simulé d'un paiement (pour tester la réconciliation manuelle/worker).
    pub fn set_payment_status(&self, payment_id: PaymentId, status: GatewayPaymentStatus) {
        if let Ok(mut guard) = self.state.write() {
            if let Some(existing) = guard.records.get_mut(&payment_id) {
                existing.status = status;
            } else if let Ok(wave_ref) =
                PaymentReference::parse(&format!("wave_mock_{}", payment_id.as_uuid()))
            {
                let ref_str = wave_ref.as_str().to_owned();
                guard.records.insert(
                    payment_id,
                    MockPaymentRecord {
                        wave_reference: wave_ref,
                        amount_centimes: 0,
                        status,
                    },
                );
                guard.wave_refs.insert(ref_str, payment_id);
            }
        }
    }

    /// Enregistre un paiement orphelin côté passerelle (simule un timeout réseau où Wave a bien reçu
    /// et traité la requête alors que le client n'a jamais reçu la réponse).
    pub fn seed_remote_orphan(
        &self,
        payment_id: PaymentId,
        wave_reference: PaymentReference,
        amount_centimes: i64,
        status: GatewayPaymentStatus,
    ) {
        if let Ok(mut guard) = self.state.write() {
            let ref_str = wave_reference.as_str().to_owned();
            guard.records.insert(
                payment_id,
                MockPaymentRecord {
                    wave_reference,
                    amount_centimes,
                    status,
                },
            );
            guard.wave_refs.insert(ref_str, payment_id);
        }
    }

    /// Nombre total d'appels reçus par [`PaymentGateway::initiate`].
    #[must_use]
    pub fn initiate_call_count(&self) -> usize {
        self.initiate_calls.load(Ordering::SeqCst)
    }

    /// Retourne le secret webhook configuré (usage tests uniquement pour signer des payloads).
    #[must_use]
    pub fn webhook_secret_for_signing(&self) -> &str {
        &self.webhook_secret
    }
}

impl PaymentGateway for MockGateway {
    fn mode_name(&self) -> &'static str {
        "mock"
    }

    fn is_simulated(&self) -> bool {
        true
    }

    fn initiate(
        &self,
        req: &GatewayInitiateRequest,
    ) -> BoxFuture<'_, Result<GatewayInitiateResponse, PaymentGatewayError>> {
        let req = req.clone();
        Box::pin(async move {
            self.initiate_calls.fetch_add(1, Ordering::SeqCst);
            let behavior = self
                .behavior
                .read()
                .map_or(MockGatewayBehavior::DelayedProcessing, |g| g.clone());

            match behavior {
                MockGatewayBehavior::Timeout => {
                    return Err(PaymentGatewayError::Timeout(
                        "timeout simulé par MockGateway".to_owned(),
                    ));
                }
                MockGatewayBehavior::Unavailable => {
                    return Err(PaymentGatewayError::Unavailable(
                        "indisponibilité 503 simulée par MockGateway".to_owned(),
                    ));
                }
                MockGatewayBehavior::ImmediateFailure { code, message } => {
                    return Err(PaymentGatewayError::Rejected { code, message });
                }
                MockGatewayBehavior::DelayedProcessing | MockGatewayBehavior::ImmediateSuccess => {}
            }

            let mut guard = self.state.write().map_err(|_| {
                PaymentGatewayError::Unavailable("verrou mock empoisonné".to_owned())
            })?;

            // Idempotence côté passerelle sur `Idempotency-Key`
            if let Some(existing_id) = guard.idempotency_keys.get(&req.idempotency_key.as_uuid())
                && let Some(rec) = guard.records.get(existing_id)
            {
                return Ok(GatewayInitiateResponse {
                    wave_reference: rec.wave_reference.clone(),
                    checkout_url: None,
                    status: rec.status.clone(),
                });
            }

            let short_hex: String = req
                .payment_id
                .as_uuid()
                .simple()
                .to_string()
                .chars()
                .take(16)
                .collect();
            let wave_ref = PaymentReference::parse(&format!("wave_mock_{short_hex}"))
                .map_err(|e| PaymentGatewayError::InvalidResponse(e.to_string()))?;

            let status = match behavior {
                MockGatewayBehavior::ImmediateSuccess => GatewayPaymentStatus::Succeeded,
                _ => GatewayPaymentStatus::Processing,
            };

            let ref_str = wave_ref.as_str().to_owned();
            guard.records.insert(
                req.payment_id,
                MockPaymentRecord {
                    wave_reference: wave_ref.clone(),
                    amount_centimes: req.amount.centimes(),
                    status: status.clone(),
                },
            );
            guard.wave_refs.insert(ref_str, req.payment_id);
            guard
                .idempotency_keys
                .insert(req.idempotency_key.as_uuid(), req.payment_id);

            Ok(GatewayInitiateResponse {
                wave_reference: wave_ref,
                checkout_url: None,
                status,
            })
        })
    }

    fn get_status(
        &self,
        wave_reference: Option<&PaymentReference>,
        client_reference: PaymentId,
    ) -> BoxFuture<'_, Result<GatewayPaymentStatusReport, PaymentGatewayError>> {
        let wave_ref = wave_reference.map(|r| r.as_str().to_owned());
        Box::pin(async move {
            let guard = self.state.read().map_err(|_| {
                PaymentGatewayError::Unavailable("verrou mock empoisonné".to_owned())
            })?;

            let rec = guard.records.get(&client_reference).or_else(|| {
                wave_ref
                    .as_deref()
                    .and_then(|r| guard.wave_refs.get(r))
                    .and_then(|id| guard.records.get(id))
            });

            match rec {
                Some(found) => Ok(GatewayPaymentStatusReport {
                    wave_reference: Some(found.wave_reference.clone()),
                    status: found.status.clone(),
                    amount_centimes: (found.amount_centimes > 0).then_some(found.amount_centimes),
                }),
                None => Ok(GatewayPaymentStatusReport {
                    wave_reference: None,
                    status: GatewayPaymentStatus::NotFound,
                    amount_centimes: None,
                }),
            }
        })
    }

    fn verify_webhook(
        &self,
        signature_header: Option<&str>,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
        verify_wave_webhook_signature_and_parse(
            &self.webhook_secret,
            self.webhook_tolerance_secs,
            signature_header,
            raw_body,
            now,
        )
    }
}

// =============================================================================
// WaveSandboxGateway — Client HTTP (FORMAT À VALIDER SUR DOC OFFICIELLE WAVE)
// =============================================================================

/// Paramètres de construction de [`WaveSandboxGateway`].
#[derive(Clone)]
pub struct WaveSandboxConfig {
    /// URL de base explicite (`WAVE_API_URL`, ex. `https://api.wave.com` ou serveur mock local).
    pub api_url: String,
    /// Clé Bearer Wave (`WAVE_API_KEY`, jamais journalisée).
    pub api_key: String,
    /// Secret HMAC webhook (`WAVE_WEBHOOK_SECRET`, jamais journalisé).
    pub webhook_secret: String,
    /// Fenêtre anti-rejeu webhook en secondes.
    pub webhook_tolerance_secs: i64,
    /// Timeout HTTP par tentative en millisecondes.
    pub http_timeout_ms: u64,
    /// Nombre maximal de retries sur erreurs réseau/5xx/429 (avec la même `Idempotency-Key`).
    pub max_retries: u32,
}

impl fmt::Debug for WaveSandboxConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WaveSandboxConfig")
            .field("api_url", &self.api_url)
            .field("api_key", &"[REDACTED]")
            .field("webhook_secret", &"[REDACTED]")
            .field("webhook_tolerance_secs", &self.webhook_tolerance_secs)
            .field("http_timeout_ms", &self.http_timeout_ms)
            .field("max_retries", &self.max_retries)
            .finish_non_exhaustive()
    }
}

/// Adaptateur HTTP vers l'API Wave Payout.
///
/// **FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE** :
/// le schéma exact des requêtes/réponses (`POST /v1/payout`, `GET /v1/payout/{id}`,
/// `GET /v1/payouts?client_reference=...`) et des payloads webhook doit être confirmé
/// contractuellement avec Wave Business avant toute bascule hors simulation.
#[derive(Clone)]
pub struct WaveSandboxGateway {
    client: Client,
    base_url: String,
    api_key: String,
    webhook_secret: String,
    webhook_tolerance_secs: i64,
    max_retries: u32,
}

impl fmt::Debug for WaveSandboxGateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WaveSandboxGateway")
            .field("base_url", &self.base_url)
            .field("api_key", &"[REDACTED]")
            .field("webhook_secret", &"[REDACTED]")
            .field("webhook_tolerance_secs", &self.webhook_tolerance_secs)
            .field("max_retries", &self.max_retries)
            .finish_non_exhaustive()
    }
}

impl WaveSandboxGateway {
    /// Construit le client HTTP `reqwest` (`rustls`, timeouts stricts, zéro secret dans `Debug`).
    pub fn new(config: WaveSandboxConfig) -> Result<Self, AppError> {
        let timeout = Duration::from_millis(config.http_timeout_ms.max(100));
        let connect_timeout = Duration::from_millis(config.http_timeout_ms.clamp(100, 3_000));
        let client = Client::builder()
            .timeout(timeout)
            .connect_timeout(connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| AppError::Internal(format!("initialisation client HTTP Wave: {err}")))?;

        Ok(Self {
            client,
            base_url: config.api_url.trim_end_matches('/').to_owned(),
            api_key: config.api_key,
            webhook_secret: config.webhook_secret,
            webhook_tolerance_secs: config.webhook_tolerance_secs.max(1),
            max_retries: config.max_retries.min(5),
        })
    }

    async fn send_initiate_attempt(
        &self,
        url: &str,
        idempotency_key: &str,
        body: &Value,
    ) -> Result<GatewayInitiateResponse, (PaymentGatewayError, bool)> {
        let resp = self
            .client
            .post(url)
            .bearer_auth(&self.api_key)
            .header("Idempotency-Key", idempotency_key)
            .json(body)
            .send()
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    (
                        PaymentGatewayError::Timeout("timeout HTTP Wave".to_owned()),
                        true,
                    )
                } else {
                    (
                        PaymentGatewayError::Unavailable(format!("erreur réseau Wave: {err}")),
                        true,
                    )
                }
            })?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();

        if status.is_success() {
            let parsed = parse_wave_payout_response(&text)
                .map_err(|e| (PaymentGatewayError::InvalidResponse(e), false))?;
            return Ok(parsed);
        }

        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err((
                PaymentGatewayError::Unavailable(format!(
                    "HTTP {} retourné par Wave",
                    status.as_u16()
                )),
                true,
            ));
        }

        // 4xx déterministe : pas de retry, rejet métier propre (zéro fuite de secret)
        let (code, message) = extract_wave_error_fields(&text, status);
        Err((PaymentGatewayError::Rejected { code, message }, false))
    }
}

impl PaymentGateway for WaveSandboxGateway {
    fn mode_name(&self) -> &'static str {
        "sandbox"
    }

    fn is_simulated(&self) -> bool {
        // Amendement 2 : `simulated: true` en mode mock ET sandbox
        true
    }

    fn initiate(
        &self,
        req: &GatewayInitiateRequest,
    ) -> BoxFuture<'_, Result<GatewayInitiateResponse, PaymentGatewayError>> {
        let req = req.clone();
        Box::pin(async move {
            // FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE
            let url = format!("{}/v1/payout", self.base_url);
            let idempotency_key = req.idempotency_key.to_string();
            let body = json!({
                "currency": "XOF",
                "receive_amount": req.amount.to_wave_receive_amount(),
                "mobile": req.recipient_phone.as_str(),
                "name": req.recipient_name,
                "client_reference": req.payment_id.to_string(),
                "payment_reason": req.payment_reason,
            });

            let mut last_err = PaymentGatewayError::Unavailable("aucune tentative".to_owned());
            for attempt in 0..=self.max_retries {
                match self
                    .send_initiate_attempt(&url, &idempotency_key, &body)
                    .await
                {
                    Ok(ok) => return Ok(ok),
                    Err((err, retryable)) => {
                        last_err = err;
                        if !retryable || attempt == self.max_retries {
                            return Err(last_err);
                        }
                        let backoff_ms = (150_u64.saturating_mul(1_u64 << attempt)).min(2_000);
                        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                    }
                }
            }
            Err(last_err)
        })
    }

    fn get_status(
        &self,
        wave_reference: Option<&PaymentReference>,
        client_reference: PaymentId,
    ) -> BoxFuture<'_, Result<GatewayPaymentStatusReport, PaymentGatewayError>> {
        let wave_ref_opt = wave_reference.map(|r| r.as_str().to_owned());
        Box::pin(async move {
            // FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE
            // Amendement 7 : si `wave_reference` est absent (paiement orphelin après timeout),
            // recherche côté Wave par `client_reference` (`payment_id`).
            let url = match wave_ref_opt {
                Some(ref r) => format!("{}/v1/payout/{r}", self.base_url),
                None => format!(
                    "{}/v1/payouts?client_reference={}",
                    self.base_url, client_reference
                ),
            };

            let resp = self
                .client
                .get(&url)
                .bearer_auth(&self.api_key)
                .send()
                .await
                .map_err(|err| {
                    if err.is_timeout() {
                        PaymentGatewayError::Timeout("timeout réconciliation Wave".to_owned())
                    } else {
                        PaymentGatewayError::Unavailable(format!("erreur réseau Wave: {err}"))
                    }
                })?;

            let status = resp.status();
            if status == StatusCode::NOT_FOUND {
                return Ok(GatewayPaymentStatusReport {
                    wave_reference: None,
                    status: GatewayPaymentStatus::NotFound,
                    amount_centimes: None,
                });
            }

            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(PaymentGatewayError::Unavailable(format!(
                    "HTTP {} lors de la réconciliation Wave",
                    status.as_u16()
                )));
            }

            parse_wave_status_report(&text).map_err(PaymentGatewayError::InvalidResponse)
        })
    }

    fn verify_webhook(
        &self,
        signature_header: Option<&str>,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
        verify_wave_webhook_signature_and_parse(
            &self.webhook_secret,
            self.webhook_tolerance_secs,
            signature_header,
            raw_body,
            now,
        )
    }
}

fn parse_wave_payout_response(text: &str) -> Result<GatewayInitiateResponse, String> {
    let val: Value = serde_json::from_str(text).map_err(|e| format!("JSON invalide: {e}"))?;
    let id_raw = val
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "champ 'id' manquant dans la réponse Wave".to_owned())?;
    let wave_reference =
        PaymentReference::parse(id_raw).map_err(|e| format!("référence Wave invalide: {e}"))?;
    let checkout_url = val
        .get("checkout_url")
        .or_else(|| val.get("wave_launch_url"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let raw_status = val
        .get("status")
        .and_then(Value::as_str)
        .or(Some("processing"));
    let err_msg = val
        .get("payout_error")
        .and_then(|e| e.get("error_message"))
        .and_then(Value::as_str);
    let status = map_wave_status(raw_status, None, err_msg).map_err(|e| e.to_string())?;
    Ok(GatewayInitiateResponse {
        wave_reference,
        checkout_url,
        status,
    })
}

fn parse_wave_status_report(text: &str) -> Result<GatewayPaymentStatusReport, String> {
    let val: Value = serde_json::from_str(text).map_err(|e| format!("JSON invalide: {e}"))?;
    // Supporte un objet unique (`/v1/payout/{id}`) ou une liste (`/v1/payouts?client_reference=...`)
    let target_opt: Option<&Value> = if let Some(arr) = val.as_array() {
        arr.first()
    } else if let Some(items) = val.get("items").and_then(Value::as_array) {
        items.first()
    } else if val.is_object() && val.get("id").is_some() {
        Some(&val)
    } else {
        None
    };

    let Some(obj) = target_opt else {
        return Ok(GatewayPaymentStatusReport {
            wave_reference: None,
            status: GatewayPaymentStatus::NotFound,
            amount_centimes: None,
        });
    };

    let wave_reference = obj
        .get("id")
        .and_then(Value::as_str)
        .map(PaymentReference::parse)
        .transpose()
        .map_err(|e| format!("référence Wave invalide: {e}"))?;
    let raw_status = obj.get("status").and_then(Value::as_str);
    let err_msg = obj
        .get("payout_error")
        .and_then(|e| e.get("error_message"))
        .and_then(Value::as_str);
    let status = map_wave_status(raw_status, None, err_msg).map_err(|e| e.to_string())?;
    let amount_centimes =
        parse_optional_webhook_amount_centimes(obj, obj).map_err(|e| e.to_string())?;

    Ok(GatewayPaymentStatusReport {
        wave_reference,
        status,
        amount_centimes,
    })
}

fn extract_wave_error_fields(text: &str, status: StatusCode) -> (String, String) {
    if let Ok(val) = serde_json::from_str::<Value>(text) {
        let code = val
            .get("code")
            .or_else(|| val.get("error_code"))
            .and_then(Value::as_str)
            .unwrap_or("wave_rejected")
            .to_owned();
        let message = val
            .get("message")
            .or_else(|| val.get("error_message"))
            .and_then(Value::as_str)
            .unwrap_or("Rejet métier retourné par Wave")
            .chars()
            .take(240)
            .collect();
        return (code, message);
    }
    (
        format!("http_{}", status.as_u16()),
        "Rejet métier retourné par la passerelle Wave".to_owned(),
    )
}

/// Construit la passerelle active (`MockGateway` par défaut, `WaveSandboxGateway` si `sandbox`).
pub fn build_payment_gateway_from_config(
    config: &AppConfig,
) -> Result<Arc<dyn PaymentGateway>, AppError> {
    match config.wave_gateway_mode {
        WaveGatewayMode::Mock => Ok(Arc::new(MockGateway::new(
            config.wave_webhook_secret.clone(),
            config.wave_webhook_tolerance_secs,
        ))),
        WaveGatewayMode::Sandbox => {
            let api_url = config.wave_api_url.clone().ok_or_else(|| {
                AppError::Internal("WAVE_API_URL manquant en mode sandbox".to_owned())
            })?;
            let api_key = config.wave_api_key.clone().ok_or_else(|| {
                AppError::Internal("WAVE_API_KEY manquant en mode sandbox".to_owned())
            })?;
            let gw = WaveSandboxGateway::new(WaveSandboxConfig {
                api_url,
                api_key,
                webhook_secret: config.wave_webhook_secret.clone(),
                webhook_tolerance_secs: config.wave_webhook_tolerance_secs,
                http_timeout_ms: config.wave_http_timeout_ms,
                max_retries: config.wave_http_max_retries,
            })?;
            Ok(Arc::new(gw))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use sunustock_domain::{PaymentAmount, PaymentIdempotencyKey, WavePhoneNumber};

    #[test]
    fn webhook_signature_accepts_multiple_v1_rejects_bad_sig_expired_and_bad_json()
    -> Result<(), Box<dyn std::error::Error>> {
        let secret = "wave_test_secret_at_least_32_chars";
        let now = Utc
            .with_ymd_and_hms(2026, 12, 8, 10, 0, 0)
            .single()
            .ok_or("ts")?;
        let ts = now.timestamp();
        let pid = PaymentId::new();
        let body = serde_json::to_vec(&json!({
            "id": "evt_12345",
            "type": "payout.succeeded",
            "data": {
                "id": "pt-wave-001",
                "client_reference": pid.to_string(),
                "status": "succeeded",
                "receive_amount": "188800",
                "currency": "XOF"
            }
        }))?;

        // 1. Multi-v1 : première signature ancienne (invalide), seconde valide -> acceptée !
        let valid_sig = compute_wave_hmac_hex(secret, &ts.to_string(), &body);
        let multi_header = format!("t={ts},v1={},v1={valid_sig}", "0".repeat(64));
        let verified =
            verify_wave_webhook_signature_and_parse(secret, 300, Some(&multi_header), &body, now)?;
        assert_eq!(verified.event_id, "evt_12345");
        assert_eq!(verified.client_reference, Some(pid));
        assert_eq!(verified.wave_reference.as_deref(), Some("pt-wave-001"));
        assert_eq!(verified.amount_centimes, Some(18_880_000));
        assert_eq!(verified.currency.as_deref(), Some("XOF"));
        assert_eq!(verified.gateway_status, GatewayPaymentStatus::Succeeded);

        // 2. Signature invalide -> 401 AVANT parsing JSON (même si corps non JSON !)
        let bad_sig_header = format!("t={ts},v1={}", "f".repeat(64));
        assert!(matches!(
            verify_wave_webhook_signature_and_parse(
                secret,
                300,
                Some(&bad_sig_header),
                b"not json at all",
                now
            ),
            Err(WebhookVerificationError::InvalidSignature)
        ));

        // 3. Timestamp hors tolérance -> 401
        let old_ts = ts - 301;
        let old_header = compute_wave_signature_header(secret, old_ts, &body);
        assert!(matches!(
            verify_wave_webhook_signature_and_parse(secret, 300, Some(&old_header), &body, now),
            Err(WebhookVerificationError::TimestampOutOfTolerance { delta_seconds: 301 })
        ));

        // 4. Signature valide mais JSON malformé -> 400 MalformedPayload
        let bad_json = b"{invalid-json";
        let valid_bad_json_hdr = compute_wave_signature_header(secret, ts, bad_json);
        assert!(matches!(
            verify_wave_webhook_signature_and_parse(
                secret,
                300,
                Some(&valid_bad_json_hdr),
                bad_json,
                now
            ),
            Err(WebhookVerificationError::MalformedPayload(_))
        ));

        // 5. Fallback event_id = SHA-256 du corps brut quand le JSON n'a pas de champ `id`
        let no_id_body = br#"{"status":"failed","client_reference":"01930000-0000-7000-8810-000000000001","error_message":"solde insuffisant"}"#;
        let no_id_hdr = compute_wave_signature_header(secret, ts, no_id_body);
        let parsed_no_id = verify_wave_webhook_signature_and_parse(
            secret,
            300,
            Some(&no_id_hdr),
            no_id_body,
            now,
        )?;
        assert_eq!(parsed_no_id.event_id, parsed_no_id.payload_sha256);
        assert_eq!(parsed_no_id.event_id.len(), 64);
        assert!(matches!(
            parsed_no_id.gateway_status,
            GatewayPaymentStatus::Failed { .. }
        ));
        Ok(())
    }

    #[tokio::test]
    async fn mock_gateway_supports_idempotency_orphan_lookup_and_redacts_debug()
    -> Result<(), Box<dyn std::error::Error>> {
        let gw = MockGateway::new("super_secret_webhook_hmac_value", 300);
        assert!(gw.is_simulated());
        assert!(!format!("{gw:?}").contains("super_secret_webhook_hmac_value"));

        let req = GatewayInitiateRequest {
            payment_id: PaymentId::new(),
            idempotency_key: PaymentIdempotencyKey::new(),
            amount: PaymentAmount::from_fcfa(50_000)?,
            recipient_phone: WavePhoneNumber::parse("+221775101001")?,
            recipient_name: "SOCOCIM".to_owned(),
            payment_reason: "Règlement BC-2026-0002".to_owned(),
        };
        let r1 = gw.initiate(&req).await?;
        let r2 = gw.initiate(&req).await?;
        assert_eq!(r1.wave_reference, r2.wave_reference);
        assert_eq!(r1.status, GatewayPaymentStatus::Processing);

        // Réconciliation par client_reference seul (cas orphelin wave_reference = None)
        gw.set_payment_status(req.payment_id, GatewayPaymentStatus::Succeeded);
        let report = gw.get_status(None, req.payment_id).await?;
        assert_eq!(report.status, GatewayPaymentStatus::Succeeded);
        assert_eq!(report.wave_reference, Some(r1.wave_reference));

        let orphan_id = PaymentId::new();
        gw.seed_remote_orphan(
            orphan_id,
            PaymentReference::parse("wave_orphan_test_1")?,
            250_000,
            GatewayPaymentStatus::Processing,
        );
        let rep_orphan = gw.get_status(None, orphan_id).await?;
        assert_eq!(rep_orphan.status, GatewayPaymentStatus::Processing);
        assert_eq!(rep_orphan.amount_centimes, Some(250_000));
        assert_eq!(gw.mode_name(), "mock");
        Ok(())
    }

    #[test]
    fn build_gateway_from_config_handles_mock_and_sandbox_and_redacts_secrets()
    -> Result<(), Box<dyn std::error::Error>> {
        let base = HashMap::from([
            (
                "DATABASE_URL".to_owned(),
                "postgres://sunustock:pass@localhost:5432/sunustock".to_owned(),
            ),
            (
                "JWT_SECRET".to_owned(),
                "sunustock-dev-secret-key-at-least-32-chars".to_owned(),
            ),
        ]);
        let mock_cfg = AppConfig::from_map(&base)?;
        let mock_gw = build_payment_gateway_from_config(&mock_cfg)?;
        assert_eq!(mock_gw.mode_name(), "mock");
        assert!(mock_gw.is_simulated());

        let mut sbx_vars = base;
        sbx_vars.insert("WAVE_GATEWAY_MODE".to_owned(), "sandbox".to_owned());
        sbx_vars.insert("WAVE_API_URL".to_owned(), "https://api.wave.com".to_owned());
        sbx_vars.insert(
            "WAVE_API_KEY".to_owned(),
            "wave_sandbox_secret_api_key_xyz".to_owned(),
        );
        sbx_vars.insert(
            "WAVE_WEBHOOK_SECRET".to_owned(),
            "wave_sandbox_secret_hmac_xyz_123456".to_owned(),
        );
        let sbx_cfg = AppConfig::from_map(&sbx_vars)?;
        let sbx_gw = build_payment_gateway_from_config(&sbx_cfg)?;
        assert_eq!(sbx_gw.mode_name(), "sandbox");
        assert!(sbx_gw.is_simulated());

        let dbg_cfg = WaveSandboxConfig {
            api_url: "https://api.wave.com".to_owned(),
            api_key: "secret_api_should_not_leak".to_owned(),
            webhook_secret: "secret_hmac_should_not_leak".to_owned(),
            webhook_tolerance_secs: 300,
            http_timeout_ms: 1_000,
            max_retries: 2,
        };
        let dbg_str = format!("{dbg_cfg:?}");
        assert!(!dbg_str.contains("secret_api_should_not_leak"));
        assert!(!dbg_str.contains("secret_hmac_should_not_leak"));
        let direct = WaveSandboxGateway::new(dbg_cfg)?;
        let gw_dbg = format!("{direct:?}");
        assert!(!gw_dbg.contains("secret_api_should_not_leak"));
        assert!(!gw_dbg.contains("secret_hmac_should_not_leak"));

        // Variantes de parse_wave_status_report et extract_wave_error_fields
        let arr_rep =
            parse_wave_status_report(r#"[{"id":"pt-arr","status":"processing","amount":"5000"}]"#)?;
        assert_eq!(arr_rep.amount_centimes, Some(500_000));
        let empty_rep = parse_wave_status_report(r#"{"items":[]}"#)?;
        assert_eq!(empty_rep.status, GatewayPaymentStatus::NotFound);
        let (code, msg) = extract_wave_error_fields("plain text error", StatusCode::BAD_REQUEST);
        assert_eq!(code, "http_400");
        assert_ne!(msg, "");
        Ok(())
    }
}
