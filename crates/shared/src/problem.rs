//! Représentation d'erreur conforme **RFC 7807** (`application/problem+json`).

use serde::{Deserialize, Serialize};

/// Détail d'une erreur de validation sur un champ précis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FieldValidationError {
    /// Nom du champ en erreur.
    #[cfg_attr(feature = "openapi", schema(example = "sale_price_centimes"))]
    pub field: String,
    /// Message explicite en français.
    #[cfg_attr(
        feature = "openapi",
        schema(
            example = "Le prix de vente TTC doit être un multiple exact de 100 centimes (FCFA entier)."
        )
    )]
    pub message: String,
}

/// Réponse d'erreur normalisée RFC 7807 (`application/problem+json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProblemDetails {
    /// URI identifiant le type de problème.
    #[serde(rename = "type")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "https://sunustock.sn/problems/unauthorized")
    )]
    pub problem_type: String,
    /// Résumé court lisible.
    #[cfg_attr(feature = "openapi", schema(example = "Unauthorized"))]
    pub title: String,
    /// Code de statut HTTP.
    #[cfg_attr(feature = "openapi", schema(example = 401))]
    pub status: u16,
    /// Explication sécurisée (jamais de trace interne ni de fuite d'existence de compte).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Jeton d'authentification manquant ou expiré.")
    )]
    pub detail: String,
    /// Chemin de la requête concernée.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "/api/v1/products"))]
    pub instance: Option<String>,
    /// Erreurs de champs optionnelles (`422`).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub errors: Vec<FieldValidationError>,
}

impl ProblemDetails {
    /// Construit une réponse RFC 7807 standard.
    #[must_use]
    pub fn new(
        problem_type: impl Into<String>,
        title: impl Into<String>,
        status: u16,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            problem_type: problem_type.into(),
            title: title.into(),
            status,
            detail: detail.into(),
            instance: None,
            errors: Vec::new(),
        }
    }

    /// Ajoute le chemin d'instance HTTP.
    #[must_use]
    pub fn with_instance(mut self, instance: impl Into<String>) -> Self {
        self.instance = Some(instance.into());
        self
    }

    /// Ajoute des erreurs de validation par champ.
    #[must_use]
    pub fn with_errors(mut self, errors: Vec<FieldValidationError>) -> Self {
        self.errors = errors;
        self
    }
}
