//! Cœur métier pur de `SunuStock`.
//!
//! Ce crate ne possède aucune dépendance vers un framework HTTP, une base de données
//! ou un runtime asynchrone particulier (architecture hexagonale stricte).

pub mod auth;
pub mod catalog;

pub use auth::{
    AuditEntry, Email, LOCKOUT_DURATION_MINUTES, MAX_FAILED_LOGIN_ATTEMPTS, PasswordPolicy,
    Permission, RefreshTokenRecord, Role, UserAccount, UserId, role_has_permission,
};
pub use catalog::{
    Category, CategoryCode, CategoryDeletionMode, CategoryId, CategoryName, CategoryUsageCounts,
    MAX_CATEGORY_DEPTH, PackagingConversion, Product, ProductId, ProductName, Sku, StockStatus,
    UnitOfMeasure, VatRate, WarehouseId, evaluate_stock_status,
};

use std::future::Future;
use std::pin::Pin;
use thiserror::Error;

/// Erreurs métier du domaine `SunuStock`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DomainError {
    /// Dépassement arithmétique sur une valeur monétaire ou quantitative.
    #[error("dépassement arithmétique détecté")]
    ArithmeticOverflow,
    /// Montant monétaire négatif interdit.
    #[error("un montant ne peut pas être négatif: {0}")]
    NegativeMoney(i64),
    /// Quantité négative interdite (invariant RG-06).
    #[error("le stock ne peut jamais être négatif: {0}")]
    NegativeQuantity(i64),
    /// Quantité strictement positive requise (ex. facteur de conditionnement, mouvement).
    #[error("une quantité strictement positive est requise: {0}")]
    NonPositiveQuantity(i64),
    /// Code-barres EAN-13 invalide (invariant RG-03).
    #[error("code-barres EAN-13 invalide: {0}")]
    InvalidBarcode(String),
    /// SKU produit invalide.
    #[error("SKU produit invalide: {0}")]
    InvalidSku(String),
    /// Nom produit invalide.
    #[error("nom de produit invalide: {0}")]
    InvalidProductName(String),
    /// Code catégorie invalide.
    #[error("code catégorie invalide: {0}")]
    InvalidCategoryCode(String),
    /// Nom catégorie invalide.
    #[error("nom de catégorie invalide: {0}")]
    InvalidCategoryName(String),
    /// Unité de mesure inconnue (`RG-05`).
    #[error("unité de mesure invalide: {0}")]
    InvalidUnitOfMeasure(String),
    /// Taux de TVA non supporté (`RG-02` : 0 ou 1800 bps).
    #[error("taux de TVA invalide (attendu 0 ou 1800 bps): {0}")]
    InvalidVatRate(i16),
    /// Conditionnement fournisseur invalide.
    #[error("conditionnement fournisseur invalide: {0}")]
    InvalidPackaging(String),
    /// Statut de stock inconnu (`ok`, `low`, `out_of_stock`).
    #[error("statut de stock invalide: {0}")]
    InvalidStockStatus(String),
    /// Cycle détecté dans la hiérarchie des catégories (`RG-04`).
    #[error("cycle détecté dans la hiérarchie des catégories")]
    CategoryCycle,
    /// Profondeur de catégorie supérieure à 2 niveaux (`RG-04`).
    #[error("profondeur maximale de catégorie dépassée (2 niveaux : Famille -> Sous-famille)")]
    CategoryMaxDepthExceeded,
    /// Rattachement à une catégorie archivée interdit.
    #[error("impossible de rattacher un élément à une catégorie archivée")]
    ArchivedCategory,
    /// Suppression de catégorie refusée car elle contient des sous-catégories actives.
    #[error("impossible de supprimer une catégorie qui contient des sous-catégories actives")]
    CategoryHasChildren,
    /// Suppression de catégorie refusée car elle contient des produits actifs.
    #[error("impossible de supprimer une catégorie qui contient des produits actifs")]
    CategoryHasProducts,
    /// Mouvement de stock interdit sur un produit archivé (`RG-25`).
    #[error("un produit archivé ({0}) ne peut plus recevoir de mouvements de stock")]
    ArchivedProductMovementForbidden(ProductId),
    /// Adresse email invalide.
    #[error("adresse email invalide: {0}")]
    InvalidEmail(String),
    /// Rôle RBAC inconnu.
    #[error("rôle utilisateur invalide: {0}")]
    InvalidRole(String),
    /// Mot de passe non conforme à `PasswordPolicy`.
    #[error("mot de passe non conforme: {0}")]
    WeakPassword(String),
    /// Dépendance technique indisponible vue au travers d'un port.
    #[error("dépendance indisponible ({dependency}): {reason}")]
    DependencyUnavailable {
        /// Nom logique de la dépendance (ex. `postgres`).
        dependency: &'static str,
        /// Motif technique synthétique.
        reason: String,
    },
}

/// Montant monétaire exprimé en centimes de FCFA (XOF, 1 FCFA = 100 centimes — RG-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Money(i64);

impl Money {
    /// Construit un montant non négatif en centimes de FCFA.
    pub fn from_centimes(centimes: i64) -> Result<Self, DomainError> {
        if centimes < 0 {
            return Err(DomainError::NegativeMoney(centimes));
        }
        Ok(Self(centimes))
    }

    /// Construit un montant à partir d'un entier FCFA (multiplié par 100).
    pub fn from_fcfa(fcfa: i64) -> Result<Self, DomainError> {
        let centimes = fcfa
            .checked_mul(100)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_centimes(centimes)
    }

    /// Retourne la valeur interne en centimes de FCFA.
    #[must_use]
    pub const fn centimes(self) -> i64 {
        self.0
    }

    /// Additionne deux montants en vérifiant l'absence d'overflow.
    pub fn checked_add(self, rhs: Self) -> Result<Self, DomainError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(DomainError::ArithmeticOverflow)
    }

    /// Arrondit au FCFA entier le plus proche (multiple de 100 centimes — RG-01).
    pub fn round_fcfa(self) -> Result<Self, DomainError> {
        let remainder = self.0 % 100;
        let base = self.0 - remainder;
        if remainder >= 50 {
            base.checked_add(100)
                .map(Self)
                .ok_or(DomainError::ArithmeticOverflow)
        } else {
            Ok(Self(base))
        }
    }
}

/// Quantité physique en millièmes d'unité de base (précision 3 décimales — `RG-05`).
///
/// Plafonnée à [`Quantity::MAX_MILLIS`] (`99_999_999_999.999`) pour rester strictement
/// isomorphe aux colonnes PostgreSQL `NUMERIC(14, 3)` des migrations P4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Quantity(i64);

impl Quantity {
    /// Quantité nulle (`0.000`).
    pub const ZERO: Self = Self(0);

    /// Valeur maximale en millièmes compatible avec PostgreSQL `NUMERIC(14, 3)` (`99_999_999_999.999`).
    pub const MAX_MILLIS: i64 = 99_999_999_999_999;

    /// Construit une quantité non négative en millièmes (ex. `1500` = `1.500`).
    pub fn from_millis(millis: i64) -> Result<Self, DomainError> {
        if millis < 0 {
            return Err(DomainError::NegativeQuantity(millis));
        }
        if millis > Self::MAX_MILLIS {
            return Err(DomainError::ArithmeticOverflow);
        }
        Ok(Self(millis))
    }

    /// Construit une quantité strictement positive en millièmes (`> 0`).
    pub fn from_positive_millis(millis: i64) -> Result<Self, DomainError> {
        if millis <= 0 {
            return Err(DomainError::NonPositiveQuantity(millis));
        }
        Self::from_millis(millis)
    }

    /// Construit une quantité à partir d'un nombre entier d'unités (`units * 1000` millièmes).
    pub fn from_units(units: i64) -> Result<Self, DomainError> {
        let millis = units
            .checked_mul(1_000)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_millis(millis)
    }

    /// Retourne la valeur interne en millièmes.
    #[must_use]
    pub const fn millis(self) -> i64 {
        self.0
    }

    /// Indique si la quantité vaut zéro.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Indique si la quantité est entière (sans fraction de millième).
    #[must_use]
    pub const fn is_whole(self) -> bool {
        self.0 % 1_000 == 0
    }

    /// Additionne deux quantités en vérifiant la borne `NUMERIC(14, 3)`.
    pub fn checked_add(self, rhs: Self) -> Result<Self, DomainError> {
        let next = self
            .0
            .checked_add(rhs.0)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_millis(next)
    }

    /// Décrémente la quantité en garantissant l'invariant `stock >= 0` (RG-06).
    pub fn checked_sub(self, rhs: Self) -> Result<Self, DomainError> {
        let next = self
            .0
            .checked_sub(rhs.0)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_millis(next)
    }
}

/// Code-barres EAN-13 validé par sa clé de contrôle modulo 10 (RG-03).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Barcode(String);

impl Barcode {
    /// Valide et construit un code-barres EAN-13.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        if trimmed.len() != 13 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DomainError::InvalidBarcode(trimmed.to_owned()));
        }

        let sum: u32 = trimmed
            .bytes()
            .take(12)
            .enumerate()
            .map(|(idx, byte)| {
                let digit = u32::from(byte - b'0');
                if idx % 2 == 0 { digit } else { digit * 3 }
            })
            .sum();

        let expected_check = (10 - (sum % 10)) % 10;
        let actual_check = u32::from(trimmed.as_bytes()[12] - b'0');
        if expected_check != actual_check {
            return Err(DomainError::InvalidBarcode(trimmed.to_owned()));
        }

        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne la chaîne EAN-13 normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Future boxed pour les ports asynchrones du domaine.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Port sortant de vérification de disponibilité d'une dépendance critique (ex. PostgreSQL).
pub trait ReadinessProbe: Send + Sync {
    /// Nom logique de la dépendance vérifiée.
    fn name(&self) -> &'static str;

    /// Exécute la sonde de disponibilité.
    fn check(&self) -> BoxFuture<'_, Result<(), DomainError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_enforces_non_negative_and_rounds_fcfa() -> Result<(), DomainError> {
        assert!(Money::from_centimes(-1).is_err());
        let price = Money::from_fcfa(1_500)?;
        assert_eq!(price.centimes(), 150_000);

        let sum = price.checked_add(Money::from_centimes(55)?)?;
        assert_eq!(sum.round_fcfa()?.centimes(), 150_100);

        let down = Money::from_centimes(150_049)?.round_fcfa()?;
        assert_eq!(down.centimes(), 150_000);
        Ok(())
    }

    #[test]
    fn quantity_never_becomes_negative() -> Result<(), DomainError> {
        let stock = Quantity::from_millis(5_000)?;
        let sold = Quantity::from_millis(3_500)?;
        assert_eq!(stock.checked_sub(sold)?.millis(), 1_500);
        assert!(matches!(
            stock.checked_sub(Quantity::from_millis(6_000)?),
            Err(DomainError::NegativeQuantity(-1_000))
        ));
        Ok(())
    }

    #[test]
    fn barcode_validates_ean13_checksum() -> Result<(), DomainError> {
        let valid = Barcode::parse("4006381333931")?;
        assert_eq!(valid.as_str(), "4006381333931");

        assert!(Barcode::parse("4006381333932").is_err());
        assert!(Barcode::parse("12345").is_err());
        assert!(Barcode::parse("400638133393A").is_err());
        Ok(())
    }
}
