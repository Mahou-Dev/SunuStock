//! Adaptateurs d'infrastructure du module **Paiements fournisseurs Wave** (`P13`).

pub mod gateway;
pub mod repos;

pub use gateway::{
    MockGateway, MockGatewayBehavior, WaveSandboxConfig, WaveSandboxGateway,
    build_payment_gateway_from_config, compute_wave_hmac_hex, compute_wave_signature_header,
    verify_wave_webhook_signature_and_parse,
};
pub use repos::{
    PAYMENT_RECONCILE_ADVISORY_LOCK_KEY, PgPaymentReconciler, PgPaymentStatusProvider,
    PgSupplierPaymentRepository, PgSupplierPaymentUnitOfWork, verify_po_settled_payments_in_tx,
};
