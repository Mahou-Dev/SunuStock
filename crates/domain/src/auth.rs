//! Types forts, politique de mot de passe, verrouillage et matrice RBAC du domaine `SunuStock`.
//!
//! Sources de vérité : `docs/permissions-matrix.md` et `docs/adr/0003-auth-jwt-rbac.md`.
//! Zéro dépendance I/O, HTTP ou base de données.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

use crate::DomainError;

/// Nombre maximal d'échecs de connexion consécutifs avant verrouillage.
pub const MAX_FAILED_LOGIN_ATTEMPTS: i16 = 5;

/// Durée de verrouillage temporaire du compte (en minutes) après `MAX_FAILED_LOGIN_ATTEMPTS` échecs.
pub const LOCKOUT_DURATION_MINUTES: i64 = 15;

/// Identifiant fortement typé d'un utilisateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UserId(Uuid);

impl UserId {
    /// Génère un nouvel identifiant utilisateur `UUIDv7`.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    /// Encapsule un `Uuid` existant.
    #[must_use]
    pub const fn from_uuid(id: Uuid) -> Self {
        Self(id)
    }

    /// Extrait le `Uuid` sous-jacent.
    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl Default for UserId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Adresse email normalisée en minuscules et validée.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Email(String);

impl Email {
    /// Parse, normalise (trim + minuscules) et valide une adresse email.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let normalized = raw.trim().to_ascii_lowercase();
        if normalized.is_empty()
            || normalized.len() > 254
            || normalized.chars().any(char::is_whitespace)
        {
            return Err(DomainError::InvalidEmail(raw.to_owned()));
        }

        let mut parts = normalized.split('@');
        let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(DomainError::InvalidEmail(raw.to_owned()));
        };

        if local.is_empty()
            || local.len() > 64
            || local.starts_with('.')
            || local.ends_with('.')
            || local.contains("..")
        {
            return Err(DomainError::InvalidEmail(raw.to_owned()));
        }

        if domain.len() < 3
            || !domain.contains('.')
            || domain.starts_with('.')
            || domain.ends_with('.')
            || domain.contains("..")
            || domain
                .split('.')
                .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
        {
            return Err(DomainError::InvalidEmail(raw.to_owned()));
        }

        let valid_chars = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
        };
        if !valid_chars(local) || !valid_chars(domain) {
            return Err(DomainError::InvalidEmail(raw.to_owned()));
        }

        Ok(Self(normalized))
    }

    /// Retourne la représentation normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Retourne la partie locale avant `@` (utilisée par `PasswordPolicy`).
    #[must_use]
    pub fn local_part(&self) -> &str {
        self.0.split('@').next().unwrap_or("")
    }
}

impl fmt::Display for Email {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Rôles applicatifs RBAC (`docs/permissions-matrix.md`, `RG-23`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Administrateur : gouvernance complète (utilisateurs, dépôts, Wave, audit).
    Admin,
    /// Gestionnaire de stock : catalogue, achats, réceptions, stock, transferts, alertes, analytique.
    StockManager,
    /// Vendeur : lecture catalogue/stock de son dépôt et ventes comptoir (remise <= 10 %).
    Seller,
}

impl Role {
    /// Tous les rôles disponibles.
    pub const ALL: [Self; 3] = [Self::Admin, Self::StockManager, Self::Seller];

    /// Représentation canonique (identique à l'enum PostgreSQL `user_role`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::StockManager => "stock_manager",
            Self::Seller => "seller",
        }
    }

    /// Vérifie si ce rôle dispose d'une permission selon `docs/permissions-matrix.md`.
    #[must_use]
    pub const fn has_permission(self, permission: Permission) -> bool {
        role_has_permission(self, permission)
    }

    /// Retourne la liste complète des permissions accordées à ce rôle.
    #[must_use]
    pub fn permissions(self) -> Vec<Permission> {
        Permission::ALL
            .iter()
            .copied()
            .filter(|perm| self.has_permission(*perm))
            .collect()
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "admin" => Ok(Self::Admin),
            "stock_manager" => Ok(Self::StockManager),
            "seller" => Ok(Self::Seller),
            other => Err(DomainError::InvalidRole(other.to_owned())),
        }
    }
}

/// Permissions granulaires extraites de `docs/permissions-matrix.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    // Catalogue (EP-01)
    CatalogRead,
    CatalogViewCost,
    CatalogWrite,
    CatalogArchive,
    // Approvisionnement (EP-02)
    SupplierRead,
    SupplierWrite,
    PurchaseOrderRead,
    PurchaseOrderWrite,
    PurchaseOrderReceive,
    // Stock, Multi-dépôts & Ventes comptoir (EP-03)
    StockRead,
    StockMovementsRead,
    SaleCreate,
    SaleDiscountStandard,
    SaleDiscountUnlimited,
    SaleReturn,
    StockLossAndAdjustment,
    StockTransfer,
    OfflineConflictResolve,
    // Alertes (EP-04)
    AlertManage,
    AlertBannerRead,
    NotificationsManage,
    // Analytique & Exports (EP-05)
    AnalyticsDashboardRead,
    OwnSalesSummaryRead,
    ReportsExport,
    // Paiements fournisseurs Wave (EP-06)
    SupplierPaymentRead,
    SupplierPaymentManage,
    // Administration, Sécurité & Traçabilité (EP-07)
    AuthSelf,
    UsersManage,
    WarehousesManage,
    AuditLogRead,
}

impl Permission {
    /// Exhaustivité de toutes les permissions (utilisée pour tester chaque cellule de la matrice).
    pub const ALL: [Self; 30] = [
        Self::CatalogRead,
        Self::CatalogViewCost,
        Self::CatalogWrite,
        Self::CatalogArchive,
        Self::SupplierRead,
        Self::SupplierWrite,
        Self::PurchaseOrderRead,
        Self::PurchaseOrderWrite,
        Self::PurchaseOrderReceive,
        Self::StockRead,
        Self::StockMovementsRead,
        Self::SaleCreate,
        Self::SaleDiscountStandard,
        Self::SaleDiscountUnlimited,
        Self::SaleReturn,
        Self::StockLossAndAdjustment,
        Self::StockTransfer,
        Self::OfflineConflictResolve,
        Self::AlertManage,
        Self::AlertBannerRead,
        Self::NotificationsManage,
        Self::AnalyticsDashboardRead,
        Self::OwnSalesSummaryRead,
        Self::ReportsExport,
        Self::SupplierPaymentRead,
        Self::SupplierPaymentManage,
        Self::AuthSelf,
        Self::UsersManage,
        Self::WarehousesManage,
        Self::AuditLogRead,
    ];

    /// Représentation textuelle canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CatalogRead => "catalog:read",
            Self::CatalogViewCost => "catalog:view_cost",
            Self::CatalogWrite => "catalog:write",
            Self::CatalogArchive => "catalog:archive",
            Self::SupplierRead => "supplier:read",
            Self::SupplierWrite => "supplier:write",
            Self::PurchaseOrderRead => "purchase_order:read",
            Self::PurchaseOrderWrite => "purchase_order:write",
            Self::PurchaseOrderReceive => "purchase_order:receive",
            Self::StockRead => "stock:read",
            Self::StockMovementsRead => "stock:movements_read",
            Self::SaleCreate => "sale:create",
            Self::SaleDiscountStandard => "sale:discount_standard",
            Self::SaleDiscountUnlimited => "sale:discount_unlimited",
            Self::SaleReturn => "sale:return",
            Self::StockLossAndAdjustment => "stock:loss_and_adjustment",
            Self::StockTransfer => "stock:transfer",
            Self::OfflineConflictResolve => "offline_conflict:resolve",
            Self::AlertManage => "alert:manage",
            Self::AlertBannerRead => "alert:banner_read",
            Self::NotificationsManage => "notifications:manage",
            Self::AnalyticsDashboardRead => "analytics:dashboard_read",
            Self::OwnSalesSummaryRead => "analytics:own_sales_read",
            Self::ReportsExport => "reports:export",
            Self::SupplierPaymentRead => "supplier_payment:read",
            Self::SupplierPaymentManage => "supplier_payment:manage",
            Self::AuthSelf => "auth:self",
            Self::UsersManage => "users:manage",
            Self::WarehousesManage => "warehouses:manage",
            Self::AuditLogRead => "audit_log:read",
        }
    }
}

/// Matrice explicite `Role × Permission` alignée sur `docs/permissions-matrix.md`.
///
/// - `Admin` : toutes les permissions.
/// - `StockManager` : opérations catalogue, approvisionnement, stock, ventes, alertes, analytique
///   et lecture des paiements (cloisonnée fail-closed aux dépôts `user_warehouses` sur
///   `purchase_orders.warehouse_id`, cf. `docs/permissions-matrix.md` §6) ; **jamais** paiements
///   Wave sortants, gestion utilisateurs, dépôts ni audit global.
/// - `Seller` : consultation catalogue/stock de son dépôt, ventes comptoir (+ remise <= 10 %),
///   avertissements caisse, propre récapitulatif de caisse et propre session.
#[must_use]
pub const fn role_has_permission(role: Role, permission: Permission) -> bool {
    match role {
        Role::Admin => true,
        Role::StockManager => !matches!(
            permission,
            Permission::NotificationsManage
                | Permission::SupplierPaymentManage
                | Permission::UsersManage
                | Permission::WarehousesManage
                | Permission::AuditLogRead
        ),
        Role::Seller => matches!(
            permission,
            Permission::CatalogRead
                | Permission::StockRead
                | Permission::SaleCreate
                | Permission::SaleDiscountStandard
                | Permission::AlertBannerRead
                | Permission::OwnSalesSummaryRead
                | Permission::AuthSelf
        ),
    }
}

/// Politique de robustesse des mots de passe (`OWASP ASVS L1`).
pub struct PasswordPolicy;

impl PasswordPolicy {
    /// Longueur minimale obligatoire.
    pub const MIN_LENGTH: usize = 10;
    /// Longueur maximale acceptée (protection anti-DoS Argon2).
    pub const MAX_LENGTH: usize = 128;

    /// Liste de mots de passe triviaux / courants systématiquement refusés (insensible à la casse).
    const TRIVIAL_PASSWORDS: [&'static str; 20] = [
        "password123",
        "password1234",
        "passw0rd123",
        "1234567890",
        "123456789012",
        "0123456789",
        "9876543210",
        "azerty1234",
        "azertyuiop",
        "qwerty1234",
        "qwertyuiop",
        "sunustock1",
        "sunustock123",
        "sunustock2026",
        "ziguinchor",
        "ziguinchor1",
        "admin12345",
        "administrateur",
        "motdepasse",
        "welcome123",
    ];

    /// Valide un mot de passe candidat vis-à-vis de la politique et de l'email optionnel.
    pub fn validate(password: &str, email: Option<&Email>) -> Result<(), DomainError> {
        let char_count = password.chars().count();
        if char_count < Self::MIN_LENGTH {
            return Err(DomainError::WeakPassword(format!(
                "le mot de passe doit contenir au moins {} caractères",
                Self::MIN_LENGTH
            )));
        }
        if char_count > Self::MAX_LENGTH {
            return Err(DomainError::WeakPassword(format!(
                "le mot de passe ne doit pas dépasser {} caractères",
                Self::MAX_LENGTH
            )));
        }

        let lower = password.to_ascii_lowercase();
        if Self::TRIVIAL_PASSWORDS.contains(&lower.as_str()) {
            return Err(DomainError::WeakPassword(
                "mot de passe trop courant ou trivial".to_owned(),
            ));
        }

        // Refus d'un mot de passe composé d'un seul caractère répété (ex. "aaaaaaaaaa")
        if let Some(first) = password.chars().next()
            && password.chars().all(|c| c == first)
        {
            return Err(DomainError::WeakPassword(
                "mot de passe composé d'un seul caractère répété".to_owned(),
            ));
        }

        // Refus si le mot de passe contient la partie locale de l'email (>= 4 caractères)
        if let Some(addr) = email {
            let local = addr.local_part();
            if local.len() >= 4 && lower.contains(local) {
                return Err(DomainError::WeakPassword(
                    "le mot de passe ne doit pas contenir l'adresse email".to_owned(),
                ));
            }
        }

        let has_lower = password.chars().any(char::is_lowercase);
        let has_upper = password.chars().any(char::is_uppercase);
        let has_digit = password.chars().any(|c| c.is_ascii_digit());
        let has_symbol = password.chars().any(|c| !c.is_alphanumeric());
        let classes =
            u8::from(has_lower) + u8::from(has_upper) + u8::from(has_digit) + u8::from(has_symbol);

        // Exige au moins 3 classes sur 4 (ou phrase secrète >= 16 car. avec >= 2 classes)
        if classes < 3 && !(char_count >= 16 && classes >= 2) {
            return Err(DomainError::WeakPassword(
                "le mot de passe doit combiner au moins 3 types de caractères (minuscules, majuscules, chiffres, symboles)".to_owned(),
            ));
        }

        Ok(())
    }
}

/// Compte utilisateur dans le domaine (le `password_hash` n'est jamais exposé en DTO).
#[derive(Clone, PartialEq, Eq)]
pub struct UserAccount {
    pub id: UserId,
    pub full_name: String,
    pub email: Email,
    pub phone: Option<String>,
    pub password_hash: String,
    pub role: Role,
    pub is_active: bool,
    pub failed_login_attempts: i16,
    pub locked_until: Option<DateTime<Utc>>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl fmt::Debug for UserAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserAccount")
            .field("id", &self.id)
            .field("full_name", &self.full_name)
            .field("email", &self.email)
            .field("role", &self.role)
            .field("is_active", &self.is_active)
            .field("failed_login_attempts", &self.failed_login_attempts)
            .field("locked_until", &self.locked_until)
            .field("password_hash", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl UserAccount {
    /// Indique si le compte est actuellement verrouillé à l'instant `now`.
    #[must_use]
    pub fn is_locked(&self, now: DateTime<Utc>) -> bool {
        self.locked_until.is_some_and(|until| until > now)
    }

    /// Enregistre un échec de connexion consécutif.
    ///
    /// Retourne `true` si cet échec atteint le seuil (`5`) et verrouille le compte pour `15 min`.
    pub fn record_failed_login(&mut self, now: DateTime<Utc>) -> bool {
        // Si un verrouillage précédent a expiré, on repart d'un compteur propre.
        if self.locked_until.is_some_and(|until| until <= now) {
            self.failed_login_attempts = 0;
            self.locked_until = None;
        }

        self.failed_login_attempts = self.failed_login_attempts.saturating_add(1);
        if self.failed_login_attempts >= MAX_FAILED_LOGIN_ATTEMPTS {
            self.locked_until = Some(now + Duration::minutes(LOCKOUT_DURATION_MINUTES));
            true
        } else {
            false
        }
    }

    /// Réinitialise les échecs et verrouillages après une authentification réussie.
    pub fn record_successful_login(&mut self, now: DateTime<Utc>) {
        self.failed_login_attempts = 0;
        self.locked_until = None;
        self.last_login_at = Some(now);
    }
}

/// Enregistrement d'un refresh token haché en base (`refresh_tokens`).
#[derive(Clone, PartialEq, Eq)]
pub struct RefreshTokenRecord {
    pub id: Uuid,
    pub user_id: UserId,
    pub token_hash: String,
    pub family_id: Uuid,
    pub replaced_by_token_id: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl fmt::Debug for RefreshTokenRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshTokenRecord")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("family_id", &self.family_id)
            .field("expires_at", &self.expires_at)
            .field("revoked_at", &self.revoked_at)
            .field("token_hash", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl RefreshTokenRecord {
    /// Indique si ce token a déjà été révoqué ou roté.
    #[must_use]
    pub const fn is_revoked(&self) -> bool {
        self.revoked_at.is_some()
    }

    /// Indique si ce token est expiré à l'instant `now`.
    #[must_use]
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at <= now
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_user(now: DateTime<Utc>) -> Result<UserAccount, DomainError> {
        Ok(UserAccount {
            id: UserId::new(),
            full_name: "Mamadou Diatta".to_owned(),
            email: Email::parse("mamadou@sunustock.sn")?,
            phone: None,
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$salt$hash".to_owned(),
            role: Role::Seller,
            is_active: true,
            failed_login_attempts: 0,
            locked_until: None,
            last_login_at: None,
            created_at: now,
            updated_at: now,
        })
    }

    #[test]
    fn email_normalizes_and_rejects_invalid_addresses() -> Result<(), DomainError> {
        let parsed = Email::parse("  Admin@SunuStock.SN ")?;
        assert_eq!(parsed.as_str(), "admin@sunustock.sn");
        assert_eq!(parsed.local_part(), "admin");

        for invalid in [
            "",
            "pas-darobase",
            "@sunustock.sn",
            "user@",
            "user@localhost",
            "user@.sn",
            "user@sunu..sn",
            "user name@sunustock.sn",
            ".user@sunustock.sn",
        ] {
            assert!(
                Email::parse(invalid).is_err(),
                "Email invalide accepté: {invalid}"
            );
        }
        Ok(())
    }

    #[test]
    fn password_policy_enforces_length_complexity_and_denylist() -> Result<(), DomainError> {
        let email = Email::parse("mamadou@sunustock.sn")?;

        // Valides
        assert!(PasswordPolicy::validate("Quincaillerie#2026", Some(&email)).is_ok());
        assert!(PasswordPolicy::validate("Ziguinchor!42", Some(&email)).is_ok());
        assert!(PasswordPolicy::validate("longue passphrase 2026", Some(&email)).is_ok());

        // Trop court
        assert!(PasswordPolicy::validate("Short1!a", Some(&email)).is_err());
        // Trop long (> 128)
        let too_long = "Aa1!".repeat(33);
        assert!(PasswordPolicy::validate(&too_long, Some(&email)).is_err());
        // Triviaux
        for trivial in ["password123", "1234567890", "SunuStock123", "aaaaaaaaaa"] {
            assert!(
                PasswordPolicy::validate(trivial, Some(&email)).is_err(),
                "Mot de passe trivial accepté: {trivial}"
            );
        }
        // Contient la partie locale de l'email
        assert!(PasswordPolicy::validate("Mamadou#2026!", Some(&email)).is_err());
        // Trop peu de classes (< 3) et < 16 caractères
        assert!(PasswordPolicy::validate("abcdefghij", Some(&email)).is_err());
        assert!(PasswordPolicy::validate("abcdefgh12", Some(&email)).is_err());
        Ok(())
    }

    #[test]
    fn lockout_triggers_after_5_failures_for_15_minutes_and_resets_after_expiry()
    -> Result<(), DomainError> {
        let t0 = Utc
            .with_ymd_and_hms(2026, 12, 3, 10, 0, 0)
            .single()
            .ok_or(DomainError::ArithmeticOverflow)?;
        let mut user = sample_user(t0)?;

        for attempt in 1..5 {
            let locked = user.record_failed_login(t0 + Duration::seconds(i64::from(attempt)));
            assert!(!locked, "ne doit pas verrouiller à l'échec {attempt}");
            assert!(!user.is_locked(t0 + Duration::seconds(i64::from(attempt))));
        }

        // 5e échec -> verrouillage 15 minutes
        let t_lock = t0 + Duration::seconds(10);
        let locked = user.record_failed_login(t_lock);
        assert!(locked);
        assert_eq!(user.failed_login_attempts, 5);
        assert!(user.is_locked(t_lock + Duration::minutes(14)));
        assert!(!user.is_locked(t_lock + Duration::minutes(15)));

        // Après expiration (t + 16 min), un nouvel échec repart à 1 sans verrouiller
        let t_after = t_lock + Duration::minutes(16);
        let locked_again = user.record_failed_login(t_after);
        assert!(!locked_again);
        assert_eq!(user.failed_login_attempts, 1);

        // Connexion réussie remet à zéro
        user.record_successful_login(t_after + Duration::seconds(5));
        assert_eq!(user.failed_login_attempts, 0);
        assert!(user.locked_until.is_none());
        assert_eq!(user.last_login_at, Some(t_after + Duration::seconds(5)));
        Ok(())
    }

    #[test]
    fn rbac_matrix_matches_every_cell_of_permissions_matrix_doc() {
        // Matrice attendue (Permission, Admin, StockManager, Seller) — 30 × 3 = 90 cellules vérifiées
        let expected: [(Permission, bool, bool, bool); 30] = [
            // EP-01 Catalogue
            (Permission::CatalogRead, true, true, true),
            (Permission::CatalogViewCost, true, true, false),
            (Permission::CatalogWrite, true, true, false),
            (Permission::CatalogArchive, true, true, false),
            // EP-02 Approvisionnement
            (Permission::SupplierRead, true, true, false),
            (Permission::SupplierWrite, true, true, false),
            (Permission::PurchaseOrderRead, true, true, false),
            (Permission::PurchaseOrderWrite, true, true, false),
            (Permission::PurchaseOrderReceive, true, true, false),
            // EP-03 Stock & Ventes
            (Permission::StockRead, true, true, true),
            (Permission::StockMovementsRead, true, true, false),
            (Permission::SaleCreate, true, true, true),
            (Permission::SaleDiscountStandard, true, true, true),
            (Permission::SaleDiscountUnlimited, true, true, false),
            (Permission::SaleReturn, true, true, false),
            (Permission::StockLossAndAdjustment, true, true, false),
            (Permission::StockTransfer, true, true, false),
            (Permission::OfflineConflictResolve, true, true, false),
            // EP-04 Alertes
            (Permission::AlertManage, true, true, false),
            (Permission::AlertBannerRead, true, true, true),
            (Permission::NotificationsManage, true, false, false),
            // EP-05 Analytique & Exports
            (Permission::AnalyticsDashboardRead, true, true, false),
            (Permission::OwnSalesSummaryRead, true, true, true),
            (Permission::ReportsExport, true, true, false),
            // EP-06 Paiements Wave
            (Permission::SupplierPaymentRead, true, true, false),
            (Permission::SupplierPaymentManage, true, false, false),
            // EP-07 Administration & Audit
            (Permission::AuthSelf, true, true, true),
            (Permission::UsersManage, true, false, false),
            (Permission::WarehousesManage, true, false, false),
            (Permission::AuditLogRead, true, false, false),
        ];

        assert_eq!(expected.len(), Permission::ALL.len());
        for (perm, exp_admin, exp_mgr, exp_seller) in expected {
            assert_eq!(
                Role::Admin.has_permission(perm),
                exp_admin,
                "Admin mismatch for {perm:?}"
            );
            assert_eq!(
                Role::StockManager.has_permission(perm),
                exp_mgr,
                "StockManager mismatch for {perm:?}"
            );
            assert_eq!(
                Role::Seller.has_permission(perm),
                exp_seller,
                "Seller mismatch for {perm:?}"
            );
            assert_ne!(perm.as_str(), "");
        }

        // Vérification dédiée : le Vendeur n'a aucune permission d'administration, achat, stock avancé ou paiement
        assert_eq!(Role::Seller.permissions().len(), 7);
        assert_eq!(Role::StockManager.permissions().len(), 25);
        assert_eq!(Role::Admin.permissions().len(), 30);

        // Vérification explicite EP-06 (PY5 / Amendement 12) :
        // - Admin lit et pilote les paiements ;
        // - StockManager lit uniquement (cloisonné fail-closed en couche application) et ne gère jamais ;
        // - Seller n'a aucun accès aux paiements.
        assert!(Role::Admin.has_permission(Permission::SupplierPaymentRead));
        assert!(Role::Admin.has_permission(Permission::SupplierPaymentManage));
        assert!(Role::StockManager.has_permission(Permission::SupplierPaymentRead));
        assert!(!Role::StockManager.has_permission(Permission::SupplierPaymentManage));
        assert!(!Role::Seller.has_permission(Permission::SupplierPaymentRead));
        assert!(!Role::Seller.has_permission(Permission::SupplierPaymentManage));
    }

    #[test]
    fn user_account_debug_never_exposes_password_hash() -> Result<(), DomainError> {
        let now = Utc::now();
        let user = sample_user(now)?;
        let debug_str = format!("{user:?}");
        assert!(!debug_str.contains("argon2id"));
        assert!(debug_str.contains("[REDACTED]"));
        Ok(())
    }
}
