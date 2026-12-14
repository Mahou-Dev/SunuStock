//! Contrats DTO du sous-domaine **Approvisionnement** (fournisseurs, bons de commande, réceptions, historique).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

const fn default_vat_rate_bps() -> i16 {
    1800
}

const fn default_lead_time_days() -> i16 {
    7
}

// =============================================================================
// Fournisseurs (`suppliers`)
// =============================================================================

/// Représentation publique d'un fournisseur (`US-APP-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SupplierDto {
    /// Identifiant UUID du fournisseur.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub id: Uuid,
    /// Code unique normalisé en majuscules.
    #[cfg_attr(feature = "openapi", schema(example = "SUP-SOCOCIM-EX"))]
    pub code: String,
    /// Raison sociale.
    #[cfg_attr(feature = "openapi", schema(example = "Cimenterie Exemple Sénégal SA"))]
    pub name: String,
    /// Nom du contact commercial (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "Mamadou Ndiaye"))]
    pub contact_name: Option<String>,
    /// Téléphone principal normalisé.
    #[cfg_attr(feature = "openapi", schema(example = "+221770000010"))]
    pub phone: String,
    /// Adresse email normalisée (optionnelle).
    #[cfg_attr(feature = "openapi", schema(example = "ventes@fournisseur-exemple.sn"))]
    pub email: Option<String>,
    /// Adresse physique (optionnelle).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Zone Industrielle Exemple, Km 18, Dakar")
    )]
    pub address: Option<String>,
    /// Numéro Wave dédié aux règlements fournisseurs (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "+221770000010"))]
    pub wave_phone: Option<String>,
    /// Date UTC de la dernière modification du numéro Wave (détection anti-fraude < 24 h).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01T10:00:00Z"))]
    pub wave_phone_changed_at: Option<DateTime<Utc>>,
    /// Délai de paiement contractuel en jours (`>= 0`).
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub payment_terms_days: i16,
    /// Délai moyen de livraison fournisseur en jours (`0..=365`, défaut `7`).
    #[cfg_attr(feature = "openapi", schema(example = 5))]
    pub lead_time_days: i16,
    /// Statut actif du fournisseur (`false` si archivé).
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub is_active: bool,
    /// Date de création UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-09-01T08:00:00Z"))]
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01T10:00:00Z"))]
    pub updated_at: DateTime<Utc>,
    /// Date d'archivage UTC le cas échéant.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Requête de création d'un fournisseur (`POST /api/v1/suppliers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateSupplierRequest {
    /// Code unique (`2..=32` caractères alphanumériques, `-` ou `_`).
    #[cfg_attr(feature = "openapi", schema(example = "SUP-ZIG-MAT"))]
    pub code: String,
    /// Raison sociale (`2..=160` caractères).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Casamance Matériaux Exemple SARL")
    )]
    pub name: String,
    /// Nom du contact commercial (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "Ibrahima Badji"))]
    #[serde(default)]
    pub contact_name: Option<String>,
    /// Numéro de téléphone principal (`6..=20` car., ex. `+221770000011`).
    #[cfg_attr(feature = "openapi", schema(example = "+221770000011"))]
    pub phone: String,
    /// Adresse email (optionnelle).
    #[cfg_attr(feature = "openapi", schema(example = "contact@casamance-exemple.sn"))]
    #[serde(default)]
    pub email: Option<String>,
    /// Adresse physique (optionnelle).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Avenue Émile Badiane Exemple, Ziguinchor")
    )]
    #[serde(default)]
    pub address: Option<String>,
    /// Numéro Wave pour paiements fournisseurs (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "+221770000011"))]
    #[serde(default)]
    pub wave_phone: Option<String>,
    /// Délai de paiement en jours (`>= 0`, défaut `0` = comptant).
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    #[serde(default)]
    pub payment_terms_days: i16,
    /// Délai moyen de livraison fournisseur en jours (`0..=365`, défaut `7`).
    #[cfg_attr(feature = "openapi", schema(example = 5))]
    #[serde(default = "default_lead_time_days")]
    pub lead_time_days: i16,
}

/// Requête de modification partielle d'un fournisseur (`PATCH /api/v1/suppliers/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[allow(clippy::struct_excessive_bools)]
pub struct UpdateSupplierRequest {
    /// Nouveau code unique (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "SUP-ZIG-MAT-2"))]
    pub code: Option<String>,
    /// Nouvelle raison sociale (optionnelle).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Casamance Matériaux & Fer SARL")
    )]
    pub name: Option<String>,
    /// Nouveau contact commercial (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "Awa Diémé"))]
    pub contact_name: Option<String>,
    /// Si `true`, efface le contact commercial.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_contact_name: bool,
    /// Nouveau téléphone principal (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "+221770000012"))]
    pub phone: Option<String>,
    /// Nouvel email (optionnel).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "commandes@casamance-exemple.sn")
    )]
    pub email: Option<String>,
    /// Si `true`, efface l'email.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_email: bool,
    /// Nouvelle adresse physique (optionnelle).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Quartier Tilène Exemple, Ziguinchor")
    )]
    pub address: Option<String>,
    /// Si `true`, efface l'adresse physique.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_address: bool,
    /// Nouveau numéro Wave (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "+221770000012"))]
    pub wave_phone: Option<String>,
    /// Si `true`, efface le numéro Wave.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_wave_phone: bool,
    /// Nouveau délai de paiement en jours (`>= 0`, optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 45))]
    pub payment_terms_days: Option<i16>,
    /// Nouveau délai moyen de livraison en jours (`0..=365`, optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 7))]
    pub lead_time_days: Option<i16>,
    /// Active ou désactive explicitement le fournisseur (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub is_active: Option<bool>,
}

/// Résultat explicite de `DELETE /api/v1/suppliers/{id}` (`RG-25`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SupplierDeletionResponse {
    /// Identifiant du fournisseur traité.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub id: Uuid,
    /// Action effectuée : `"deleted"` (aucun historique) ou `"archived"` (BC ou paiements rattachés).
    #[cfg_attr(feature = "openapi", schema(example = "archived"))]
    pub mode: String,
    /// Horodatage UTC d'archivage si `mode == "archived"`.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:00:00Z"))]
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Page keyset de fournisseurs (`GET /api/v1/suppliers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SupplierListResponse {
    /// Fournisseurs de la page courante.
    pub items: Vec<SupplierDto>,
    /// Curseur opaque (base64url) pour la page suivante (`null` en fin de liste).
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9jdXJzb3I"))]
    pub next_cursor: Option<String>,
    /// Indique s'il existe d'autres résultats après cette page.
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub has_more: bool,
    /// Limite appliquée (`<= 100`).
    #[cfg_attr(feature = "openapi", schema(example = 20))]
    pub limit: u32,
}

// =============================================================================
// Bons de commande (`purchase_orders`) & réceptions (`goods_receipts`)
// =============================================================================

/// Ligne de commande en entrée (création ou mise à jour de brouillon).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderLineInput {
    /// Identifiant du produit actif (non archivé) à commander.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    /// Quantité commandée en millièmes d'unité de base (`> 0`, ex. `50000` = `50.000` sacs).
    #[cfg_attr(feature = "openapi", schema(example = 50_000))]
    pub ordered_quantity_millis: i64,
    /// Prix unitaire d'achat HT en centimes de FCFA (`>= 0`, ex. `410000` = `4 100 FCFA`).
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    pub unit_cost_centimes: i64,
    /// Taux de TVA en points de base (`0` = exonéré, `1800` = 18 %, défaut `1800`).
    #[cfg_attr(feature = "openapi", schema(example = 1800))]
    #[serde(default = "default_vat_rate_bps")]
    pub vat_rate_bps: i16,
}

/// Requête de création d'un bon de commande brouillon (`POST /api/v1/purchase-orders`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreatePurchaseOrderRequest {
    /// Identifiant du fournisseur actif.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub supplier_id: Uuid,
    /// Identifiant du dépôt destinataire actif.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000002")
    )]
    pub warehouse_id: Uuid,
    /// Lignes initiales du brouillon (aucun doublon de `product_id`, produits actifs).
    #[serde(default)]
    pub lines: Vec<PurchaseOrderLineInput>,
}

/// Requête de modification d'un bon de commande **brouillon uniquement** (`PATCH /api/v1/purchase-orders/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdatePurchaseOrderRequest {
    /// Version attendue pour verrouillage optimiste (OBLIGATOIRE — `409 Conflict` si divergente).
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub expected_version: i64,
    /// Nouveau fournisseur actif (optionnel).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub supplier_id: Option<Uuid>,
    /// Nouveau dépôt destinataire actif (optionnel).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000002")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Remplacement intégral des lignes du brouillon (optionnel).
    #[serde(default)]
    pub lines: Option<Vec<PurchaseOrderLineInput>>,
}

/// Requête de validation d'un bon de commande (`POST /api/v1/purchase-orders/{id}/validate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ValidatePurchaseOrderRequest {
    /// Version attendue pour verrouillage optimiste (OBLIGATOIRE — `409 Conflict` si divergente).
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub expected_version: i64,
}

/// Requête d'annulation d'un bon de commande (`POST /api/v1/purchase-orders/{id}/cancel`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CancelPurchaseOrderRequest {
    /// Version attendue pour verrouillage optimiste (OBLIGATOIRE — `409 Conflict` si divergente).
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub expected_version: i64,
    /// Motif obligatoire d'annulation (`>= 5` caractères).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Rupture prolongée confirmée par le fournisseur")
    )]
    pub reason: String,
}

/// Ligne réceptionnée dans un bon de réception (`POST /api/v1/purchase-orders/{id}/receive`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReceiveLineInput {
    /// Identifiant du produit présent sur le bon de commande.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    /// Quantité physiquement réceptionnée dans cette livraison en millièmes (`> 0`).
    #[cfg_attr(feature = "openapi", schema(example = 25_000))]
    pub received_quantity_millis: i64,
    /// Numéro de lot (OBLIGATOIRE pour les produits périssables, `RG-08`).
    #[cfg_attr(feature = "openapi", schema(example = "LOT-2026-PH01"))]
    #[serde(default)]
    pub batch_number: Option<String>,
    /// Date de péremption ISO `YYYY-MM-DD` (OBLIGATOIRE et `> aujourd'hui` si périssable ; interdite sinon).
    #[cfg_attr(feature = "openapi", schema(example = "2027-06-30"))]
    #[serde(default)]
    pub expiry_date: Option<NaiveDate>,
}

/// Requête de réception (partielle ou totale) d'un bon de commande (`POST /api/v1/purchase-orders/{id}/receive`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReceivePurchaseOrderRequest {
    /// Version attendue pour verrouillage optimiste (OBLIGATOIRE — empêche toute double réception).
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub expected_version: i64,
    /// Dépôt de réception (optionnel ; par défaut le dépôt cible du bon de commande).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000002")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Référence du bon de livraison fournisseur (optionnelle).
    #[cfg_attr(feature = "openapi", schema(example = "BL-EXEMPLE-2026-084"))]
    #[serde(default)]
    pub delivery_note_ref: Option<String>,
    /// Observations de réception (optionnelles).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Première livraison conforme, reliquat prévu vendredi")
    )]
    #[serde(default)]
    pub notes: Option<String>,
    /// Lignes réceptionnées (non vide sauf clôture de reliquat sur BC déjà `partially_received`).
    #[serde(default)]
    pub lines: Vec<ReceiveLineInput>,
    /// Clôture manuelle du reliquat non livré pour passer le BC en `received` (**réservé à l'Admin**).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub close_remainder: bool,
    /// Motif obligatoire (`>= 5` car.) lorsque `close_remainder == true`.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Reliquat annulé d'un commun accord suite arrêt usine")
    )]
    #[serde(default)]
    pub close_remainder_reason: Option<String>,
}

/// Requête de passage au statut `settled` (`POST /api/v1/purchase-orders/{id}/settle`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SettlePurchaseOrderRequest {
    /// Version attendue pour verrouillage optimiste (OBLIGATOIRE — `409 Conflict` si divergente).
    #[cfg_attr(feature = "openapi", schema(example = 4))]
    pub expected_version: i64,
}

/// Ligne détaillée d'un bon de commande (prête pour l'export PDF P12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderLineDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8850-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub product_sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub product_unit: String,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_perishable: bool,
    #[cfg_attr(feature = "openapi", schema(example = 50_000))]
    pub ordered_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 25_000))]
    pub received_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 25_000))]
    pub remaining_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    pub unit_cost_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 1800))]
    pub vat_rate_bps: i16,
    #[cfg_attr(feature = "openapi", schema(example = 20_500_000))]
    pub line_subtotal_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 3_690_000))]
    pub line_vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 24_190_000))]
    pub line_total_centimes: i64,
}

/// Bon de réception physique rattaché à un bon de commande.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoodsReceiptDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8860-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000001")
    )]
    pub purchase_order_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Ziguinchor"))]
    pub warehouse_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000002")
    )]
    pub received_by: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Aïssatou Badji"))]
    pub received_by_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "BL-EXEMPLE-2026-084"))]
    pub delivery_note_ref: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Livraison partielle conforme sans palette abîmée")
    )]
    pub notes: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-10T11:30:00Z"))]
    pub received_at: DateTime<Utc>,
}

/// Représentation complète d'un bon de commande (DTO enrichi prêt pour export PDF P12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "BC-2026-0001"))]
    pub order_number: String,
    #[cfg_attr(feature = "openapi", schema(example = "validated"))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub version: i64,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub supplier_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUP-SOCOCIM-EX"))]
    pub supplier_code: String,
    #[cfg_attr(feature = "openapi", schema(example = "Cimenterie Exemple Sénégal SA"))]
    pub supplier_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "+221770000010"))]
    pub supplier_phone: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Zone Industrielle Exemple, Km 18, Dakar")
    )]
    pub supplier_address: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub warehouse_code: String,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Boucotte"))]
    pub warehouse_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 20_500_000))]
    pub subtotal_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 3_690_000))]
    pub vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 24_190_000))]
    pub total_centimes: i64,
    pub lines: Vec<PurchaseOrderLineDto>,
    pub receipts: Vec<GoodsReceiptDto>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000002")
    )]
    pub created_by: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Aïssatou Badji"))]
    pub created_by_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000001")
    )]
    pub validated_by: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "Mamadou Diatta"))]
    pub validated_by_name: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-09T09:00:00Z"))]
    pub validated_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub received_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub settled_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancelled_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancellation_reason: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-08T16:10:00Z"))]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-09T09:00:00Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Résumé d'un bon de commande pour la liste paginée (`GET /api/v1/purchase-orders`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderSummaryDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "BC-2026-0001"))]
    pub order_number: String,
    #[cfg_attr(feature = "openapi", schema(example = "partially_received"))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(example = 3))]
    pub version: i64,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub supplier_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Cimenterie Exemple Sénégal SA"))]
    pub supplier_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Boucotte"))]
    pub warehouse_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub line_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 20_500_000))]
    pub subtotal_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 3_690_000))]
    pub vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 24_190_000))]
    pub total_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-08T16:10:00Z"))]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-10T11:30:00Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Page keyset de bons de commande (`GET /api/v1/purchase-orders`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderListResponse {
    pub items: Vec<PurchaseOrderSummaryDto>,
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9jdXJzb3I"))]
    pub next_cursor: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub has_more: bool,
    #[cfg_attr(feature = "openapi", schema(example = 20))]
    pub limit: u32,
}

/// Entrée chronologique de transition d'état (`GET /api/v1/purchase-orders/{id}/history`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderHistoryItemDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8870-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000001")
    )]
    pub purchase_order_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "draft"))]
    pub from_status: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "validated"))]
    pub to_status: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000001")
    )]
    pub changed_by: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "Mamadou Diatta"))]
    pub changed_by_name: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "Validation bon de commande"))]
    pub reason: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = json!({"version": 2})))]
    pub metadata: Option<Value>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-09T09:00:00Z"))]
    pub changed_at: DateTime<Utc>,
}

/// Historique complet des transitions d'un bon de commande.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PurchaseOrderHistoryResponse {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8800-000000000001")
    )]
    pub purchase_order_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "BC-2026-0001"))]
    pub order_number: String,
    pub items: Vec<PurchaseOrderHistoryItemDto>,
}

/// Paramètres de requête de `GET /api/v1/suppliers`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct SuppliersQueryParams {
    /// Recherche tolérante aux fautes sur la raison sociale (`pg_trgm`) ou le code fournisseur.
    #[cfg_attr(feature = "openapi", param(example = "cimenterie"))]
    pub q: Option<String>,
    /// Inclure les fournisseurs archivés / désactivés (défaut `false`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", param(example = false))]
    pub include_inactive: bool,
    /// Taille de page (`1..=100`, défaut `20`).
    #[cfg_attr(feature = "openapi", param(example = 20))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9jdXJzb3I"))]
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/purchase-orders`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct PurchaseOrdersQueryParams {
    /// Filtre par statut (`draft`, `validated`, `partially_received`, `received`, `settled`, `cancelled`).
    #[cfg_attr(feature = "openapi", param(example = "validated"))]
    pub status: Option<String>,
    /// Filtre par fournisseur.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub supplier_id: Option<Uuid>,
    /// Borne inférieure UTC sur `created_at` (ISO 8601).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-01T00:00:00Z"))]
    pub from: Option<DateTime<Utc>>,
    /// Borne supérieure UTC sur `created_at` (ISO 8601).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14T23:59:59Z"))]
    pub to: Option<DateTime<Utc>>,
    /// Taille de page (`1..=100`, défaut `20`).
    #[cfg_attr(feature = "openapi", param(example = 20))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9jdXJzb3I"))]
    pub cursor: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receive_request_requires_expected_version_and_defaults_close_remainder()
    -> Result<(), serde_json::Error> {
        let missing_version =
            serde_json::from_str::<ReceivePurchaseOrderRequest>(r#"{"lines":[]}"#);
        assert!(
            missing_version.is_err(),
            "expected_version doit être obligatoire"
        );

        let valid: ReceivePurchaseOrderRequest = serde_json::from_str(
            r#"{"expected_version": 2, "lines": [{"product_id": "0193c8a1-0000-7000-8000-000000000001", "received_quantity_millis": 10000}]}"#,
        )?;
        assert_eq!(valid.expected_version, 2);
        assert!(!valid.close_remainder);
        assert!(valid.close_remainder_reason.is_none());
        Ok(())
    }

    #[test]
    fn line_input_defaults_vat_rate_to_standard_18_percent() -> Result<(), serde_json::Error> {
        let line: PurchaseOrderLineInput = serde_json::from_str(
            r#"{"product_id":"0193c8a1-0000-7000-8000-000000000001","ordered_quantity_millis":5000,"unit_cost_centimes":410000}"#,
        )?;
        assert_eq!(line.vat_rate_bps, 1800);
        Ok(())
    }
}
