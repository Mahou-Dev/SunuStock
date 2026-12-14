//! Contrats DTO du sous-domaine **Paiements fournisseurs Wave** (`EP-06` — P13).
//!
//! Tous les montants sont exprimés en centimes de FCFA (`i64`) sans virgule flottante (`RG-01`).
//! Le numéro Mobile Money bénéficiaire n'est **jamais** fourni par la requête d'initiation :
//! il provient exclusivement de la fiche fournisseur (`suppliers.wave_phone`, Amendement 4).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Requête d'initiation d'un règlement fournisseur (`POST /api/v1/purchase-orders/{id}/payments`).
///
/// L'en-tête HTTP `Idempotency-Key` (UUID) est obligatoire (`RG-21`).
/// Aucun champ téléphone libre n'est accepté : le bénéficiaire est lu uniquement sur `suppliers.wave_phone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InitiatePaymentRequest {
    /// Montant à régler en centimes de FCFA (`> 0`, multiple exact de `100` — `RG-01`).
    #[cfg_attr(feature = "openapi", schema(example = 18_880_000))]
    pub amount_centimes: i64,
}

/// Requête d'ouverture de litige sur un règlement (`POST /api/v1/payments/{id}/dispute`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DisputePaymentRequest {
    /// Motif obligatoire du litige (`>= 5` caractères).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Le fournisseur signale un virement non reçu après 24h")
    )]
    pub reason: String,
}

/// Requête d'arbitrage / résolution d'un litige (`POST /api/v1/payments/{id}/resolve-dispute`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ResolveDisputeRequest {
    /// Issue de l'arbitrage : `"pay_supplier"` (`paid` / `resolved_supplier`)
    /// ou `"refund_cancel"` (`dispute` / `refunded_cancelled`).
    #[cfg_attr(feature = "openapi", schema(example = "pay_supplier"))]
    pub outcome: String,
    /// Justification obligatoire de la décision (`>= 5` caractères).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Justificatif Wave vérifié et confirmé par la comptabilité")
    )]
    pub reason: String,
}

/// Représentation publique d'un règlement fournisseur Wave (`supplier_payments`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SupplierPaymentDto {
    /// Identifiant unique du règlement (`UUIDv7`).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8810-000000000001")
    )]
    pub id: Uuid,
    /// Identifiant du bon de commande rattaché.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000002")
    )]
    pub purchase_order_id: Uuid,
    /// Numéro séquentiel du bon de commande (`BC-AAAA-NNNN`).
    #[cfg_attr(feature = "openapi", schema(example = "BC-2026-0002"))]
    pub order_number: String,
    /// Identifiant du fournisseur bénéficiaire.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000003")
    )]
    pub supplier_id: Uuid,
    /// Raison sociale du fournisseur.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Casamance Fer & Acier Exemple SARL")
    )]
    pub supplier_name: String,
    /// Montant du règlement en centimes de FCFA (`i64`).
    #[cfg_attr(feature = "openapi", schema(example = 18_880_000))]
    pub amount_centimes: i64,
    /// Montant exact en FCFA entiers (`amount_centimes / 100`).
    #[cfg_attr(feature = "openapi", schema(example = 188_800))]
    pub amount_fcfa: i64,
    /// Statut métier canonique (`pending`, `paid`, `dispute`).
    #[cfg_attr(feature = "openapi", schema(example = "pending"))]
    pub status: String,
    /// Libellé métier français canonique (`en_attente`, `payé`, `litige`).
    #[cfg_attr(feature = "openapi", schema(example = "en_attente"))]
    pub status_label_fr: String,
    /// Sous-état opérationnel précis (`initiated`, `succeeded`, `failed`, `dispute_opened`,
    /// `resolved_supplier`, `refunded_cancelled`).
    #[cfg_attr(feature = "openapi", schema(example = "initiated"))]
    pub sub_status: String,
    /// Libellé d'affichage français du sous-état (ex. `"Remboursé / Annulé (litige)"`).
    #[cfg_attr(feature = "openapi", schema(example = "En attente (initié)"))]
    pub sub_status_label_fr: String,
    /// Numéro Mobile Money bénéficiaire figé à l'initiation (issu de `suppliers.wave_phone`).
    #[cfg_attr(feature = "openapi", schema(example = "+221770000010"))]
    pub recipient_phone: String,
    /// Référence retournée par la passerelle Wave (si connue).
    #[cfg_attr(feature = "openapi", schema(example = "wave_mock_01930000"))]
    pub wave_reference: Option<String>,
    /// URL de suivi / checkout sandbox éventuelle.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub wave_checkout_url: Option<String>,
    /// Clé d'idempotence UUID fournie à l'initiation (`RG-21`).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8820-000000000001")
    )]
    pub idempotency_key: Uuid,
    /// Motif de litige si un litige a été ouvert.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub dispute_reason: Option<String>,
    /// Motif d'échec passerelle le cas échéant.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub failure_reason: Option<String>,
    /// Motif d'arbitrage lors de la clôture du litige.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub resolution_reason: Option<String>,
    /// Indique explicitement que la passerelle fonctionne en mode simulé (`mock` ou `sandbox`, Amendement 2).
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub simulated: bool,
    /// Indique si le numéro Wave du fournisseur a été modifié moins de 24 h avant l'initiation (Amendement 4).
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub recent_phone_change_flagged: bool,
    /// Version optimiste du règlement.
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub version: i64,
    /// Identifiant de l'Administrateur ayant initié le règlement.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000001")
    )]
    pub initiated_by: Uuid,
    /// Date d'initiation UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:00:00Z"))]
    pub initiated_at: DateTime<Utc>,
    /// Date de confirmation de paiement UTC (`paid`).
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub settled_at: Option<DateTime<Utc>>,
    /// Date de dernière mise à jour UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:00:01Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Liste des règlements rattachés à un bon de commande avec synthèse financière (`GET /purchase-orders/{id}/payments`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderPaymentsResponse {
    /// Identifiant du bon de commande.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000002")
    )]
    pub purchase_order_id: Uuid,
    /// Numéro du bon de commande (`BC-AAAA-NNNN`).
    #[cfg_attr(feature = "openapi", schema(example = "BC-2026-0002"))]
    pub order_number: String,
    /// Statut actuel du bon de commande.
    #[cfg_attr(feature = "openapi", schema(example = "received"))]
    pub order_status: String,
    /// Total TTC du bon de commande en centimes de FCFA.
    #[cfg_attr(feature = "openapi", schema(example = 18_880_000))]
    pub order_total_centimes: i64,
    /// Cumul payé confirmé en centimes de FCFA.
    #[cfg_attr(feature = "openapi", schema(example = 10_000_000))]
    pub paid_centimes: i64,
    /// Cumul actuellement en attente de confirmation passerelle (`initiated`).
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub pending_centimes: i64,
    /// Cumul actuellement en litige ouvert (`dispute_opened`).
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub open_dispute_centimes: i64,
    /// Reste à payer confirmé (`max(0, total - paid)`).
    #[cfg_attr(feature = "openapi", schema(example = 8_880_000))]
    pub remaining_due_centimes: i64,
    /// Capacité maximale encore initiable (`max(0, total - engagé)`).
    #[cfg_attr(feature = "openapi", schema(example = 8_880_000))]
    pub remaining_initiatable_centimes: i64,
    /// `true` si le BC remplit les conditions de règlement pour passer à `settled`.
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_fully_settled_for_po: bool,
    /// `true` lorsque l'instance tourne avec une passerelle simulée (`mock` ou `sandbox`).
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub simulated: bool,
    /// Règlements du bon de commande (du plus récent au plus ancien).
    pub items: Vec<SupplierPaymentDto>,
}

/// Entrée d'historique de transition d'état d'un règlement (`payment_status_history`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PaymentStatusHistoryEntryDto {
    /// Identifiant de l'entrée d'historique.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8830-000000000001")
    )]
    pub id: Uuid,
    /// Identifiant du règlement concerné.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8810-000000000001")
    )]
    pub payment_id: Uuid,
    /// Statut métier avant transition (`None` à l'initiation).
    #[cfg_attr(feature = "openapi", schema(example = "pending"))]
    pub from_status: Option<String>,
    /// Statut métier après transition.
    #[cfg_attr(feature = "openapi", schema(example = "paid"))]
    pub to_status: String,
    /// Sous-état avant transition (`None` à l'initiation).
    #[cfg_attr(feature = "openapi", schema(example = "initiated"))]
    pub from_sub_status: Option<String>,
    /// Sous-état après transition.
    #[cfg_attr(feature = "openapi", schema(example = "succeeded"))]
    pub to_sub_status: String,
    /// Identifiant de l'utilisateur acteur (`None` si webhook ou worker automatique).
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub changed_by: Option<Uuid>,
    /// Motif ou description de la transition.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Confirmation webhook Wave (payout.succeeded)")
    )]
    pub reason: Option<String>,
    /// Métadonnées techniques assainies (sans secret).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!({"event_id": "evt_wave_exemple_001"})))]
    pub metadata: Option<Value>,
    /// Horodatage UTC de la transition.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:02:00Z"))]
    pub changed_at: DateTime<Utc>,
}

/// Historique chronologique complet d'un règlement (`GET /api/v1/payments/{id}/history`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PaymentHistoryResponse {
    /// Identifiant du règlement.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8810-000000000001")
    )]
    pub payment_id: Uuid,
    /// Transitions ordonnées chronologiquement (`changed_at ASC, id ASC`).
    pub items: Vec<PaymentStatusHistoryEntryDto>,
}

/// Résultat d'une réconciliation manuelle avec la passerelle (`POST /api/v1/payments/{id}/reconcile`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PaymentReconcileResultDto {
    /// État du règlement après réconciliation.
    pub payment: SupplierPaymentDto,
    /// `true` si la réconciliation a fait évoluer l'état local du règlement.
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub changed: bool,
    /// Statut brut rapporté par la passerelle (`processing`, `succeeded`, `failed`, `not_found`, `skipped`).
    #[cfg_attr(feature = "openapi", schema(example = "succeeded"))]
    pub gateway_status: String,
    /// Indique explicitement que la passerelle fonctionne en mode simulé.
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub simulated: bool,
}

/// Données internes du webhook Wave (**FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE**).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WaveWebhookPayloadDataDto {
    /// Référence Wave du décaissement (`wave_reference`).
    #[cfg_attr(feature = "openapi", schema(example = "wave_mock_01930000"))]
    pub id: String,
    /// Identifiant interne `SunuStock` transmis à l'initiation (`supplier_payments.id`).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8810-000000000001")
    )]
    pub client_reference: String,
    /// État rapporté par Wave (`processing`, `succeeded`, `failed`).
    #[cfg_attr(feature = "openapi", schema(example = "succeeded"))]
    pub status: String,
    /// Montant perçu en FCFA entiers (FORMAT À VALIDER sur le portail partenaire Wave).
    #[cfg_attr(feature = "openapi", schema(example = "188800"))]
    pub receive_amount: String,
    /// Code devise attendu (`XOF`).
    #[cfg_attr(feature = "openapi", schema(example = "XOF"))]
    pub currency: String,
}

/// Charge utile JSON du webhook entrant Wave (`POST /api/v1/webhooks/wave`).
///
/// **FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WaveWebhookPayloadDto {
    /// Identifiant unique de l'événement Wave (utilisé pour l'idempotence `wave_webhook_events`).
    #[cfg_attr(feature = "openapi", schema(example = "evt_wave_exemple_20261214_01"))]
    pub id: String,
    /// Type d'événement Wave (`payout.succeeded`, `payout.failed`, `payout.processing`).
    #[serde(rename = "type")]
    #[cfg_attr(feature = "openapi", schema(example = "payout.succeeded"))]
    pub event_type: String,
    /// Objet métier détaillant le décaissement (**FORMAT À VALIDER**).
    pub data: WaveWebhookPayloadDataDto,
}

/// Accusé de réception neutre retourné au serveur webhook Wave (`POST /api/v1/webhooks/wave`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WaveWebhookAckResponse {
    /// Indique que le webhook authentifié a été reçu.
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub received: bool,
    /// Résultat synthétique (`processed`, `duplicate_ignored`, `already_settled`, `unknown_payment_logged`).
    #[cfg_attr(feature = "openapi", schema(example = "processed"))]
    pub outcome: String,
    /// Identifiant d'événement retenu pour la déduplication.
    #[cfg_attr(feature = "openapi", schema(example = "evt_wave_exemple_20261214_01"))]
    pub event_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initiate_payment_request_rejects_unknown_phone_field() {
        let with_phone = r#"{"amount_centimes": 100000, "recipient_phone": "+221770000000"}"#;
        let parsed: Result<InitiatePaymentRequest, _> = serde_json::from_str(with_phone);
        assert!(parsed.is_err());

        let valid = r#"{"amount_centimes": 100000}"#;
        let ok: Result<InitiatePaymentRequest, _> = serde_json::from_str(valid);
        assert_eq!(
            ok.ok(),
            Some(InitiatePaymentRequest {
                amount_centimes: 100_000
            })
        );
    }
}
