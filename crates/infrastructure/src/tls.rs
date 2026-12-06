//! Configuration TLS 1.3 hybride post-quantique (`X25519MLKEM768`) avec `rustls` + `aws-lc-rs`.
//!
//! Vérifié sur `rustls = "=0.23.46"` (`default = ["aws_lc_rs", "logging", "prefer-post-quantum", ...]`) :
//! `rustls::crypto::aws_lc_rs::DEFAULT_KX_GROUPS` place `X25519MLKEM768` en première priorité.
//! Ce module construit explicitement la liste ordonnée des groupes `[X25519MLKEM768, X25519, SECP256R1, SECP384R1]`
//! afin de garantir la négociation hybride post-quantique sans dépendre implicitement d'un défaut externe.

use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::path::Path;
use std::sync::{Arc, Once};
use sunustock_application::AppError;

static PROVIDER_INIT: Once = Once::new();

/// Construit le `CryptoProvider` `aws-lc-rs` configuré avec **`X25519MLKEM768` en 1re priorité**,
/// suivi des groupes classiques de repli pour compatibilité clients hérités.
#[must_use]
pub fn pq_aws_lc_crypto_provider() -> CryptoProvider {
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![
        kx_group::X25519MLKEM768,
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
    ];
    provider
}

/// Installe le `CryptoProvider` `aws-lc-rs` hybride post-quantique comme provider global du processus
/// (idempotent — utilisé au démarrage de `sunustock-api`, `sunustock-worker` et `sqlx`).
pub fn install_pq_crypto_provider() {
    PROVIDER_INIT.call_once(|| {
        let _ = pq_aws_lc_crypto_provider().install_default();
    });
}

/// Construit une `ServerConfig` TLS `rustls` (`X25519MLKEM768` prioritaire, ALPN `h2` / `http/1.1`)
/// depuis une chaîne de certificats PEM et une clé privée PEM en mémoire.
pub fn build_pq_tls_server_config_from_pem(
    cert_pem: &[u8],
    key_pem: &[u8],
) -> Result<Arc<ServerConfig>, AppError> {
    install_pq_crypto_provider();

    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| AppError::Internal(format!("certificat TLS PEM invalide: {err}")))?;
    if certs.is_empty() {
        return Err(AppError::Internal(
            "aucun certificat X.509 trouvé dans le fichier PEM".to_owned(),
        ));
    }

    let key = PrivateKeyDer::from_pem_slice(key_pem)
        .map_err(|err| AppError::Internal(format!("clé privée TLS PEM invalide: {err}")))?;

    let provider = Arc::new(pq_aws_lc_crypto_provider());
    let mut cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| AppError::Internal(format!("versions TLS rustls invalides: {err}")))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| AppError::Internal(format!("configuration certificat/clé TLS: {err}")))?;

    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

/// Charge les fichiers PEM (`TLS_CERT_PATH`, `TLS_KEY_PATH`) et construit la `ServerConfig` PQ hybride.
pub fn build_pq_tls_server_config_from_files(
    cert_path: &Path,
    key_path: &Path,
) -> Result<Arc<ServerConfig>, AppError> {
    let cert_pem = std::fs::read(cert_path).map_err(|err| {
        AppError::Internal(format!(
            "lecture certificat TLS '{}': {err}",
            cert_path.display()
        ))
    })?;
    let key_pem = std::fs::read(key_path).map_err(|err| {
        AppError::Internal(format!(
            "lecture clé privée TLS '{}': {err}",
            key_path.display()
        ))
    })?;
    build_pq_tls_server_config_from_pem(&cert_pem, &key_pem)
}

/// Construit une `ClientConfig` TLS `rustls` (`X25519MLKEM768` en 1re priorité) avec un store racine donné.
pub fn build_pq_tls_client_config(
    root_store: RootCertStore,
) -> Result<Arc<ClientConfig>, AppError> {
    install_pq_crypto_provider();
    let provider = Arc::new(pq_aws_lc_crypto_provider());
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| AppError::Internal(format!("versions TLS client invalides: {err}")))?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::NamedGroup;
    use rustls_pki_types::ServerName;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_rustls::{TlsAcceptor, TlsConnector};

    #[tokio::test]
    async fn negotiates_hybrid_x25519_mlkem768_group_over_tls13()
    -> Result<(), Box<dyn std::error::Error>> {
        // Vérification directe de l'ordre des groupes du CryptoProvider
        let provider = pq_aws_lc_crypto_provider();
        assert_eq!(
            provider.kx_groups.first().map(|g| g.name()),
            Some(NamedGroup::X25519MLKEM768)
        );

        // Certificat éphémère auto-signé pour localhost
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
        let cert_pem = certified.cert.pem();
        let key_pem = certified.signing_key.serialize_pem();

        let server_cfg =
            build_pq_tls_server_config_from_pem(cert_pem.as_bytes(), key_pem.as_bytes())?;
        let acceptor = TlsAcceptor::from(server_cfg);

        let mut root_store = RootCertStore::empty();
        let cert_der = CertificateDer::from_pem_slice(cert_pem.as_bytes())?;
        root_store.add(cert_der)?;
        let client_cfg = build_pq_tls_client_config(root_store)?;
        let connector = TlsConnector::from(client_cfg);

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;

        let server_task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await?;
            let mut tls = acceptor.accept(tcp).await?;
            let server_group = tls
                .get_ref()
                .1
                .negotiated_key_exchange_group()
                .map(rustls::crypto::SupportedKxGroup::name);
            tls.write_all(b"OK-PQ").await?;
            tls.shutdown().await?;
            Ok::<Option<NamedGroup>, Box<dyn std::error::Error + Send + Sync>>(server_group)
        });

        let tcp_client = TcpStream::connect(addr).await?;
        let domain = ServerName::try_from("localhost".to_owned())?;
        let mut tls_client = connector.connect(domain, tcp_client).await?;
        let client_group = tls_client
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(rustls::crypto::SupportedKxGroup::name);
        let protocol = tls_client.get_ref().1.protocol_version();

        let mut buf = Vec::new();
        tls_client.read_to_end(&mut buf).await?;
        assert_eq!(buf, b"OK-PQ");

        let server_group = server_task
            .await?
            .map_err(|err| format!("server task failed: {err}"))?;

        assert_eq!(protocol, Some(rustls::ProtocolVersion::TLSv1_3));
        assert_eq!(client_group, Some(NamedGroup::X25519MLKEM768));
        assert_eq!(server_group, Some(NamedGroup::X25519MLKEM768));
        Ok(())
    }
}
