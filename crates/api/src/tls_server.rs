//! Serveur HTTPS natif (`tokio-rustls` + `aws-lc-rs` hybride `X25519MLKEM768`) pour `Axum`.
//!
//! Activé optionnellement lorsque `TLS_CERT_PATH` et `TLS_KEY_PATH` sont fournis.
//! Supporte HTTP/1.1 et HTTP/2 (via ALPN) et injecte `ConnectInfo<SocketAddr>` dans
//! chaque requête pour préserver le rate-limiting par IP (`tower_governor`) et l'audit.

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use hyper::Request;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use rustls::ServerConfig;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tower_service::Service;

/// Délai maximal autorisé pour la poignée de main TLS (protection contre les connexions lentes).
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Démarre le serveur HTTPS `Axum` sur `listener` avec la configuration `rustls` fournie
/// (échange de clés hybride post-quantique `X25519MLKEM768` prioritaire) et arrêt propre.
pub async fn serve_tls<F>(
    listener: TcpListener,
    tls_config: Arc<ServerConfig>,
    router: Router,
    shutdown: F,
) -> std::io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let acceptor = TlsAcceptor::from(tls_config);
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            () = &mut shutdown => {
                break;
            }
            accept_res = listener.accept() => {
                let (tcp_stream, peer_addr) = match accept_res {
                    Ok(conn) => conn,
                    Err(err) => {
                        tracing::warn!(error = %err, "Erreur d'acceptation TCP sur l'écouteur TLS");
                        continue;
                    }
                };

                let _ = tcp_stream.set_nodelay(true);
                let acceptor = acceptor.clone();
                let router = router.clone();

                tokio::spawn(async move {
                    let handshake = tokio::time::timeout(
                        TLS_HANDSHAKE_TIMEOUT,
                        acceptor.accept(tcp_stream),
                    )
                    .await;

                    let tls_stream = match handshake {
                        Ok(Ok(stream)) => stream,
                        Ok(Err(err)) => {
                            tracing::debug!(%peer_addr, error = %err, "Échec de poignée de main TLS");
                            return;
                        }
                        Err(_) => {
                            tracing::debug!(%peer_addr, "Timeout de poignée de main TLS");
                            return;
                        }
                    };

                    {
                        let (_, server_conn) = tls_stream.get_ref();
                        let kx_group = server_conn
                            .negotiated_key_exchange_group()
                            .map(|g| format!("{:?}", g.name()));
                        tracing::debug!(
                            %peer_addr,
                            tls_version = ?server_conn.protocol_version(),
                            kx_group = ?kx_group,
                            "Connexion TLS établie"
                        );
                    }

                    let io = TokioIo::new(tls_stream);
                    let hyper_service = service_fn(move |req: Request<Incoming>| {
                        let mut router = router.clone();
                        async move {
                            let mut axum_req = req.map(Body::new);
                            axum_req.extensions_mut().insert(ConnectInfo(peer_addr));
                            router.call(axum_req).await
                        }
                    });

                    if let Err(err) = AutoConnBuilder::new(TokioExecutor::new())
                        .serve_connection_with_upgrades(io, hyper_service)
                        .await
                    {
                        tracing::debug!(%peer_addr, error = %err, "Connexion HTTP/TLS interrompue");
                    }
                });
            }
        }
    }

    Ok(())
}
