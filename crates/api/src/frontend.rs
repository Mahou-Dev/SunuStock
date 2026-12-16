//! Adaptateur HTTP Axum pour le service mono-origine du frontend statique WASM (`ADR-0007`),
//! la négociation précompressée Brotli/Gzip, les politiques de cache, et l'en-tête CSP.

use crate::error::ApiError;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use std::path::{Path, PathBuf};
use tower::{ServiceBuilder, ServiceExt};
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};

/// Politique `Content-Security-Policy` stricte appliquée par défaut (zéro `'unsafe-inline'`).
pub const STRICT_CSP_HEADER: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' blob: data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

/// Exception CSP strictement bornée au préfixe `/swagger-ui` lorsque `OPENAPI_ENABLED=true`.
pub const SWAGGER_UI_CSP_HEADER: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

/// Directive `Cache-Control` pour `index.html`, `sw.js` et le repli SPA HTML.
pub const CACHE_CONTROL_NO_CACHE: &str = "no-cache, must-revalidate";

/// Directive `Cache-Control` pour les assets empreintés par hash (`immutable` 1 an).
pub const CACHE_CONTROL_IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// Directive `Cache-Control` pour les assets statiques non empreintés (polices, icônes, `theme-init.js`).
pub const CACHE_CONTROL_STATIC_DAY: &str = "public, max-age=86400";

/// Indique si le chemin appartient aux espaces API ou documentation qui ne doivent jamais
/// retomber sur le `index.html` du frontend SPA.
#[must_use]
pub fn is_api_or_docs_path(path: &str) -> bool {
    path == "/api"
        || path.starts_with("/api/")
        || path == "/api-docs"
        || path.starts_with("/api-docs/")
        || path == "/swagger-ui"
        || path.starts_with("/swagger-ui/")
}

/// Indique si le chemin cible l'interface Swagger UI (`/swagger-ui` ou `/swagger-ui/*`).
#[must_use]
pub fn is_swagger_ui_path(path: &str) -> bool {
    path == "/swagger-ui" || path.starts_with("/swagger-ui/")
}

/// Indique si le chemin cible une route réservée au développement (`/design-system`),
/// qui doit toujours retourner `404` en production même en repli SPA (Amendement B1-1).
#[must_use]
pub fn is_dev_only_blocked_path(path: &str) -> bool {
    path == "/design-system" || path.starts_with("/design-system/")
}

/// Détermine si un chemin pointe vers un asset empreint d'un hash hexadécimal (`>= 8` car.).
///
/// Reconnaît les formats Trunk (`<nom>-<hash16>.js`, `<nom>-<hash16>_bg.wasm`, `<nom>-<hash12>.css`).
/// Retourne `false` pour les polices, icônes ou scripts sans hash (`theme-init.js`, `sw.js`).
#[must_use]
pub fn is_hashed_asset_path(path: &str) -> bool {
    let filename = path.rsplit('/').next().unwrap_or("");
    let Some((stem_raw, ext)) = filename.rsplit_once('.') else {
        return false;
    };
    if stem_raw.is_empty() || ext.is_empty() {
        return false;
    }

    let stem = stem_raw.strip_suffix("_bg").unwrap_or(stem_raw);
    let Some((_, candidate)) = stem.rsplit_once(['-', '_']) else {
        return false;
    };
    candidate.len() >= 8 && candidate.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Calcule l'en-tête `Cache-Control` conforme à l'ADR-0007 pour un chemin statique ou repli SPA.
#[must_use]
pub fn cache_control_for_static_path(path: &str, is_spa_fallback: bool) -> &'static str {
    if is_spa_fallback || path == "/" || path == "/index.html" || path == "/sw.js" {
        CACHE_CONTROL_NO_CACHE
    } else if is_hashed_asset_path(path) {
        CACHE_CONTROL_IMMUTABLE
    } else {
        CACHE_CONTROL_STATIC_DAY
    }
}

/// Rejette explicitement les tentatives de traversée de répertoire (`..`, `%2e`, `\`).
#[must_use]
pub fn has_suspicious_traversal(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.contains('\\')
        || path.split('/').any(|seg| seg == "..")
        || lower.contains("%2e%2e")
        || lower.contains("%5c")
}

/// Indique si un chemin inconnu ressemble à une requête d'asset statique (à ne jamais rediriger
/// vers `index.html`, mais rejeter en `404` RFC 7807).
#[must_use]
pub fn has_static_asset_extension(path: &str) -> bool {
    let filename = path.rsplit('/').next().unwrap_or("");
    let Some((_, ext)) = filename.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "wasm"
            | "js"
            | "mjs"
            | "css"
            | "woff2"
            | "woff"
            | "map"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "svg"
            | "ico"
            | "json"
            | "webmanifest"
    )
}

fn rebuild_empty_request(method: &Method, uri: &Uri, headers: &HeaderMap) -> Option<Request<Body>> {
    let mut builder = Request::builder().method(method.clone()).uri(uri.clone());
    if let Some(hdrs) = builder.headers_mut() {
        for (name, value) in headers {
            hdrs.append(name, value.clone());
        }
    }
    builder.body(Body::empty()).ok()
}

fn finalize_static_response<B>(
    response: axum::http::Response<B>,
    request_path: &str,
    is_spa_fallback: bool,
) -> Response
where
    B: axum::body::HttpBody<Data = bytes::Bytes> + Send + 'static,
    B::Error: Into<axum::BoxError>,
{
    let mut resp = response.map(Body::new);
    let status = resp.status();

    if status.is_success() {
        if !is_spa_fallback
            && request_path
                .rsplit('.')
                .next()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
        {
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/wasm"),
            );
        } else if is_spa_fallback {
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
        }

        let cache_value = cache_control_for_static_path(request_path, is_spa_fallback);
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_value));
    }

    resp
}

async fn serve_index_html(
    dist_dir: &Path,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
) -> Response {
    let Some(req) = rebuild_empty_request(method, uri, headers) else {
        return ApiError::bad_request("Requête statique invalide.").into_response();
    };
    let index_path = dist_dir.join("index.html");
    let service = ServiceBuilder::new()
        .layer(CompressionLayer::new())
        .service(
            ServeFile::new(index_path)
                .precompressed_br()
                .precompressed_gzip(),
        );

    match service.oneshot(req).await {
        Ok(resp) if resp.status() != StatusCode::NOT_FOUND => {
            finalize_static_response(resp, "/index.html", true)
        }
        Ok(_) => ApiError::not_found("Page d'entrée frontend introuvable.").into_response(),
        Err(err) => {
            tracing::error!(error = %err, "Erreur interne lors du service de index.html");
            ApiError::not_found("Page d'entrée frontend introuvable.").into_response()
        }
    }
}

/// Fallback Axum servant les fichiers statiques du frontend (`FRONTEND_DIST_DIR`) avec
/// négociation précompressée (`br`/`gzip`), politiques de cache `ADR-0007` et isolation stricte `/api`.
pub(crate) async fn serve_frontend_fallback(dist_dir: PathBuf, req: Request<Body>) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let path = uri.path().to_owned();
    let headers = req.headers().clone();

    if is_api_or_docs_path(&path) || is_dev_only_blocked_path(&path) {
        return ApiError::not_found("Route introuvable.").into_response();
    }

    if has_suspicious_traversal(&path) {
        return ApiError::bad_request("Chemin invalide.").into_response();
    }

    if method != Method::GET && method != Method::HEAD {
        return ApiError::method_not_allowed().into_response();
    }

    if path == "/" || path == "/index.html" {
        return serve_index_html(&dist_dir, &method, &uri, &headers).await;
    }

    let Some(static_req) = rebuild_empty_request(&method, &uri, &headers) else {
        return ApiError::bad_request("Requête statique invalide.").into_response();
    };
    let service = ServiceBuilder::new()
        .layer(CompressionLayer::new())
        .service(
            ServeDir::new(&dist_dir)
                .append_index_html_on_directories(false)
                .precompressed_br()
                .precompressed_gzip(),
        );

    match service.oneshot(static_req).await {
        Ok(resp) if resp.status() != StatusCode::NOT_FOUND => {
            finalize_static_response(resp, &path, false)
        }
        Ok(_) if has_static_asset_extension(&path) => {
            ApiError::not_found("Ressource statique introuvable.").into_response()
        }
        Ok(_) => serve_index_html(&dist_dir, &method, &uri, &headers).await,
        Err(err) => {
            tracing::error!(error = %err, %path, "Erreur interne lors du service statique frontend");
            ApiError::not_found("Ressource statique introuvable.").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_hashed_assets_from_unhashed_static_and_no_cache_paths() {
        assert!(is_hashed_asset_path(
            "/sunustock-app-a1b2c3d4e5f67890_bg.wasm"
        ));
        assert!(is_hashed_asset_path("/assets/boot-0123456789ab.js"));
        assert!(is_hashed_asset_path("/styles/app-deadbeef1234.css"));

        assert!(!is_hashed_asset_path("/theme-init.js"));
        assert!(!is_hashed_asset_path(
            "/fonts/plus-jakarta-sans-latin-wght-normal.woff2"
        ));
        assert!(!is_hashed_asset_path("/icons/icon-192.png"));
        assert!(!is_hashed_asset_path("/favicon.svg"));
        assert!(!is_hashed_asset_path("/sw.js"));
        assert!(!is_hashed_asset_path("/index.html"));

        assert_eq!(
            cache_control_for_static_path("/", false),
            CACHE_CONTROL_NO_CACHE
        );
        assert_eq!(
            cache_control_for_static_path("/index.html", false),
            CACHE_CONTROL_NO_CACHE
        );
        assert_eq!(
            cache_control_for_static_path("/sw.js", false),
            CACHE_CONTROL_NO_CACHE
        );
        assert_eq!(
            cache_control_for_static_path("/login", true),
            CACHE_CONTROL_NO_CACHE
        );
        assert_eq!(
            cache_control_for_static_path("/sunustock-app-a1b2c3d4e5f67890_bg.wasm", false),
            CACHE_CONTROL_IMMUTABLE
        );
        assert_eq!(
            cache_control_for_static_path(
                "/fonts/plus-jakarta-sans-latin-wght-normal.woff2",
                false
            ),
            CACHE_CONTROL_STATIC_DAY
        );
        assert_eq!(
            cache_control_for_static_path("/icons/icon-192.png", false),
            CACHE_CONTROL_STATIC_DAY
        );
    }

    #[test]
    fn api_and_docs_prefixes_are_isolated_from_spa_fallback() {
        assert!(is_api_or_docs_path("/api"));
        assert!(is_api_or_docs_path("/api/v1/unknown"));
        assert!(is_api_or_docs_path("/api-docs/openapi.json"));
        assert!(is_api_or_docs_path("/swagger-ui"));
        assert!(is_api_or_docs_path("/swagger-ui/index.html"));

        assert!(!is_api_or_docs_path("/"));
        assert!(!is_api_or_docs_path("/login"));
        assert!(!is_api_or_docs_path("/catalog/123"));
        assert!(!is_api_or_docs_path("/api-status"));

        assert!(is_dev_only_blocked_path("/design-system"));
        assert!(is_dev_only_blocked_path("/design-system/buttons"));
        assert!(!is_dev_only_blocked_path("/design-system-info"));

        assert!(has_static_asset_extension("/missing-12345678.wasm"));
        assert!(has_static_asset_extension("/fonts/missing.woff2"));
        assert!(!has_static_asset_extension("/catalog/123"));
    }
}
