//! Chaînes françaises centralisées du socle `SunuStock` et formatages partagés
//! (nombres, dates Dakar UTC+0, FCFA `RG-01`).

pub use crate::api::time::{current_dakar_timestamp, format_iso_utc_dakar};
pub use sunustock_ui::{format_fcfa, format_quantity_millis};

/// Textes de l'écran de connexion (`docs/design/prototype/login.html`).
pub mod login {
    pub const PAGE_TITLE: &str = "Connexion";
    pub const PAGE_SUBTITLE: &str = "Accédez à votre boutique ou votre entrepôt.";
    pub const HERO_TITLE: &str = "Tenez votre caisse et vos stocks sans perdre une vente.";
    pub const HERO_LEAD: &str = "Pensé pour les quincailleries, dépôts de matériaux et boutiques de Casamance : simple au comptoir, précis en réserve.";
    pub const HERO_POINT_1: &str = "Encaissez vite au comptoir, au code-barres ou au toucher";
    pub const HERO_POINT_2: &str = "Soyez prévenu avant une rupture ou qu'un produit ne périme";
    pub const HERO_POINT_3: &str =
        "Suivez vos dépôts, vos paiements Wave et chaque entrée de marchandise";
    pub const HERO_FOOT: &str = "Outil quotidien de gestion de boutique et de dépôt.";
    pub const EMAIL_LABEL: &str = "Adresse e-mail";
    pub const EMAIL_PLACEHOLDER: &str = "admin@sunustock.sn";
    pub const PASSWORD_LABEL: &str = "Mot de passe";
    pub const SUBMIT_LABEL: &str = "Se connecter";
    pub const SUBMIT_LOADING: &str = "Connexion...";
    pub const EMPTY_CREDENTIALS_ERR: &str =
        "Saisissez votre adresse e-mail et votre mot de passe pour continuer.";
    pub const HELP_FOOT: &str =
        "Mot de passe oublié ou accès bloqué ? Adressez-vous au gérant de votre boutique.";
    pub const LOCKOUT_TITLE: &str = "Compte temporairement verrouillé";
    pub const LOCKOUT_EXPLANATION: &str = "Par sécurité après plusieurs tentatives échouées, l'accès est suspendu temporairement. Patientez quelques minutes ou demandez à l'administrateur de réinitialiser l'accès.";
}

/// Textes du dialogue de changement de mot de passe.
pub mod password_change {
    pub const DIALOG_TITLE: &str = "Changer le mot de passe";
    pub const DIALOG_DESC: &str =
        "Par sécurité, tous vos appareils connectés seront déconnectés après validation.";
    pub const CURRENT_LABEL: &str = "Mot de passe actuel";
    pub const NEW_LABEL: &str = "Nouveau mot de passe";
    pub const CONFIRM_LABEL: &str = "Confirmer le nouveau mot de passe";
    pub const MISMATCH_ERR: &str =
        "La confirmation ne correspond pas au nouveau mot de passe saisi.";
    pub const EMPTY_ERR: &str =
        "Renseignez votre mot de passe actuel et votre nouveau mot de passe.";
    pub const SUBMIT_LABEL: &str = "Enregistrer le mot de passe";
    pub const CANCEL_LABEL: &str = "Annuler";
}

/// Textes des pages d'erreur `403`, `404` et erreur serveur `500`.
pub mod errors {
    pub const FORBIDDEN_CODE: &str = "403";
    pub const FORBIDDEN_TITLE: &str = "Accès réservé";
    pub const FORBIDDEN_DESC: &str = "Votre rôle actuel ne permet pas d'ouvrir cet écran. La sécurité réelle reste vérifiée par le serveur.";

    pub const NOT_FOUND_CODE: &str = "404";
    pub const NOT_FOUND_TITLE: &str = "Page introuvable";
    pub const NOT_FOUND_DESC: &str =
        "Cette adresse ne correspond à aucun écran SunuStock ou a été déplacée.";

    pub const SERVER_CODE: &str = "500";
    pub const SERVER_TITLE: &str = "Service momentanément indisponible";
    pub const SERVER_DESC: &str = "Le serveur n'a pas pu répondre à votre demande. Vérifiez la connexion et réessayez dans un instant.";

    pub const BACK_HOME_LABEL: &str = "Retour à l'accueil";
    pub const RETRY_LABEL: &str = "Réessayer";
}
