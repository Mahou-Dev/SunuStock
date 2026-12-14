//! Générateur déterministe d'artefacts API `SunuStock` (`docs/openapi.yaml` et Postman v2.1.0).
//!
//! Utilisation :
//! - `cargo xtask api-docs` : génère `docs/openapi.yaml` et `docs/postman/*`
//! - `cargo xtask api-docs --check` : échoue (code 1) si une dérive est détectée sur disque
//! - `cargo xtask openapi [--check]` / `cargo xtask postman [--check]`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Map, Value, json};
use sunustock_api::build_openapi_spec;
use sunustock_api::routes::CANONICAL_TAGS;

const POSTMAN_COLLECTION_SCHEMA: &str =
    "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";
const POSTMAN_COLLECTION_ID: &str = "01930000-0000-7000-9000-000000000001";
const POSTMAN_ENV_ID: &str = "01930000-0000-7000-9000-000000000002";

const METHOD_ORDER: [&str; 5] = ["get", "post", "put", "patch", "delete"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Task {
    OpenApi,
    Postman,
    ApiDocs,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("xtask error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (task, check_only) = parse_args(&args)?;
    let root = workspace_root()?;

    let spec = build_openapi_spec(None);
    let raw_spec = serde_json::to_value(&spec)
        .map_err(|err| format!("sérialisation JSON OpenAPI impossible : {err}"))?;
    let canonical_spec = canonicalize_json(raw_spec);

    if matches!(task, Task::OpenApi | Task::ApiDocs) {
        let yaml_path = root.join("docs/openapi.yaml");
        let yaml_content = render_yaml(&canonical_spec)?;
        write_or_check(&yaml_path, &yaml_content, check_only, &root)?;
    }

    if matches!(task, Task::Postman | Task::ApiDocs) {
        let col_path = root.join("docs/postman/sunustock.postman_collection.json");
        let col_value = canonicalize_json(build_postman_collection(&canonical_spec)?);
        let col_content = render_pretty_json(&col_value)?;
        write_or_check(&col_path, &col_content, check_only, &root)?;

        let env_path = root.join("docs/postman/sunustock.postman_environment.example.json");
        let env_value = canonicalize_json(build_postman_environment());
        let env_content = render_pretty_json(&env_value)?;
        write_or_check(&env_path, &env_content, check_only, &root)?;
    }

    Ok(())
}

fn parse_args(args: &[String]) -> Result<(Task, bool), String> {
    let mut task: Option<Task> = None;
    let mut check_only = false;

    for arg in args {
        match arg.as_str() {
            "openapi" => task = Some(Task::OpenApi),
            "postman" => task = Some(Task::Postman),
            "api-docs" => task = Some(Task::ApiDocs),
            "--check" => check_only = true,
            "-h" | "--help" => {
                println!(
                    "Usage: cargo xtask <openapi|postman|api-docs> [--check]\n\
                     --check  Vérifie que les fichiers générés sur disque sont à jour sans les réécrire."
                );
                return Err("aide affichée".to_owned());
            }
            other => {
                return Err(format!(
                    "argument inconnu '{other}' (attendu : openapi | postman | api-docs [--check])"
                ));
            }
        }
    }

    let selected = task.ok_or_else(|| {
        "sous-commande manquante (utilisation : cargo xtask <openapi|postman|api-docs> [--check])"
            .to_owned()
    })?;
    Ok((selected, check_only))
}

fn workspace_root() -> Result<PathBuf, String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "impossible de localiser la racine du workspace".to_owned())
}

fn canonicalize_json(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize_json(v));
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_json).collect()),
        scalar => scalar,
    }
}

fn render_yaml(value: &Value) -> Result<String, String> {
    let mut yaml = yaml_serde::to_string(value)
        .map_err(|err| format!("génération YAML impossible : {err}"))?;
    if !yaml.ends_with('\n') {
        yaml.push('\n');
    }
    Ok(yaml)
}

fn render_pretty_json(value: &Value) -> Result<String, String> {
    let mut json_str = serde_json::to_string_pretty(value)
        .map_err(|err| format!("génération JSON impossible : {err}"))?;
    json_str.push('\n');
    Ok(json_str)
}

fn write_or_check(
    path: &Path,
    expected: &str,
    check_only: bool,
    root: &Path,
) -> Result<(), String> {
    let rel = path.strip_prefix(root).unwrap_or(path).display();
    if check_only {
        let actual = fs::read_to_string(path).map_err(|err| {
            format!(
                "fichier '{rel}' manquant ou illisible ({err}) — exécutez `cargo xtask api-docs`"
            )
        })?;
        if actual != expected {
            return Err(format!(
                "dérive détectée dans '{rel}' — régénérez avec `cargo xtask api-docs`"
            ));
        }
        println!("OK (à jour): {rel}");
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("création dossier impossible pour '{rel}' : {err}"))?;
    }
    fs::write(path, expected).map_err(|err| format!("écriture impossible pour '{rel}' : {err}"))?;
    println!("Généré: {rel}");
    Ok(())
}

fn build_postman_collection(spec: &Value) -> Result<Value, String> {
    let paths = spec
        .get("paths")
        .and_then(Value::as_object)
        .ok_or_else(|| "champ `paths` absent dans OpenAPI".to_owned())?;

    let mut folders: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (tag, _) in CANONICAL_TAGS {
        folders.insert(tag, Vec::new());
    }

    let mut sorted_paths: Vec<(&String, &Value)> = paths.iter().collect();
    sorted_paths.sort_by(|a, b| a.0.cmp(b.0));

    for (path_str, path_item) in sorted_paths {
        let Some(path_obj) = path_item.as_object() else {
            continue;
        };
        for method in METHOD_ORDER {
            let Some(op_obj) = path_obj.get(method).and_then(Value::as_object) else {
                continue;
            };
            let tag = op_obj
                .get("tags")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(Value::as_str)
                .unwrap_or("Administration");
            let item = build_postman_item(method, path_str, op_obj);
            folders.entry(tag).or_default().push(item);
        }
    }

    let folder_items: Vec<Value> = CANONICAL_TAGS
        .iter()
        .map(|(tag, desc)| {
            json!({
                "name": tag,
                "description": desc,
                "item": folders.get(tag).cloned().unwrap_or_default()
            })
        })
        .collect();

    let version = spec
        .pointer("/info/version")
        .and_then(Value::as_str)
        .unwrap_or("0.1.0");
    let description = spec
        .pointer("/info/description")
        .and_then(Value::as_str)
        .unwrap_or("Collection SunuStock API");

    Ok(json!({
        "info": {
            "_postman_id": POSTMAN_COLLECTION_ID,
            "name": format!("SunuStock API (v{version})"),
            "description": description,
            "schema": POSTMAN_COLLECTION_SCHEMA
        },
        "auth": {
            "type": "bearer",
            "bearer": [
                {
                    "key": "token",
                    "value": "{{access_token}}",
                    "type": "string"
                }
            ]
        },
        "variable": collection_variables(),
        "item": folder_items
    }))
}

fn collection_variables() -> Value {
    json!([
        { "key": "base_url", "value": "http://localhost:8080", "type": "string" },
        { "key": "access_token", "value": "", "type": "string" },
        { "key": "refresh_token", "value": "", "type": "string" },
        { "key": "demo_email", "value": "admin@exemple.sn", "type": "string" },
        { "key": "demo_password", "value": "CHANGE_ME_DEMO_PASSWORD", "type": "string" },
        { "key": "wave_webhook_secret", "value": "CHANGE_ME_WAVE_WEBHOOK_SECRET", "type": "string" },
        { "key": "warehouse_id", "value": "01930000-0000-7000-8100-000000000001", "type": "string" },
        { "key": "product_id", "value": "01930000-0000-7000-8400-000000000001", "type": "string" },
        { "key": "purchase_order_id", "value": "01930000-0000-7000-8200-000000000001", "type": "string" }
    ])
}

fn build_postman_item(method: &str, path_str: &str, op: &Map<String, Value>) -> Value {
    let method_upper = method.to_ascii_uppercase();
    let name = op
        .get("summary")
        .and_then(Value::as_str)
        .map_or_else(|| format!("{method_upper} {path_str}"), ToOwned::to_owned);
    let description = op
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let (headers, queries, path_vars, has_idempotency) = collect_parameters(path_str, op);
    let url = build_postman_url(path_str, &queries, &path_vars);
    let body = build_postman_body(path_str, op);
    let events = build_postman_events(path_str, has_idempotency);

    let mut request = Map::new();
    request.insert("method".to_owned(), json!(method_upper));
    request.insert("description".to_owned(), json!(description));
    request.insert("header".to_owned(), Value::Array(headers));
    request.insert("url".to_owned(), url);
    if let Some(auth_override) = build_auth_override(op) {
        request.insert("auth".to_owned(), auth_override);
    }
    if let Some(req_body) = body {
        request.insert("body".to_owned(), req_body);
    }

    let mut item = Map::new();
    item.insert("name".to_owned(), json!(name));
    item.insert("request".to_owned(), Value::Object(request));
    if !events.is_empty() {
        item.insert("event".to_owned(), Value::Array(events));
    }
    Value::Object(item)
}

fn collect_parameters(
    path_str: &str,
    op: &Map<String, Value>,
) -> (Vec<Value>, Vec<Value>, Vec<Value>, bool) {
    let mut headers = Vec::new();
    let mut queries = Vec::new();
    let mut path_vars = Vec::new();
    let mut seen_headers = BTreeSet::new();
    let mut seen_queries = BTreeSet::new();
    let mut seen_paths = BTreeSet::new();
    let mut has_idempotency = false;

    if let Some(params) = op.get("parameters").and_then(Value::as_array) {
        for param in params {
            let Some(p) = param.as_object() else {
                continue;
            };
            let Some(name) = p.get("name").and_then(Value::as_str) else {
                continue;
            };
            let location = p.get("in").and_then(Value::as_str).unwrap_or_default();
            let desc = p
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let required = p.get("required").and_then(Value::as_bool).unwrap_or(false);
            let example = param
                .pointer("/schema/example")
                .or_else(|| p.get("example"))
                .map_or_default(scalar_to_string);

            match location {
                "header" => {
                    if name.eq_ignore_ascii_case("Idempotency-Key") {
                        has_idempotency = true;
                        seen_headers.insert(name.to_owned());
                        headers.push(json!({
                            "key": "Idempotency-Key",
                            "value": "{{$guid}}",
                            "description": desc,
                            "disabled": !required
                        }));
                    } else if seen_headers.insert(name.to_owned()) {
                        let val = if name.eq_ignore_ascii_case("Wave-Signature") {
                            "{{wave_signature_computed}}".to_owned()
                        } else {
                            example
                        };
                        headers.push(json!({
                            "key": name,
                            "value": val,
                            "description": desc,
                            "disabled": !required
                        }));
                    }
                }
                "query" if seen_queries.insert(name.to_owned()) => {
                    queries.push(json!({
                        "key": name,
                        "value": example,
                        "description": desc,
                        "disabled": true
                    }));
                }
                "path" if seen_paths.insert(name.to_owned()) => {
                    let val = if example.is_empty() {
                        default_path_var_value(name, path_str)
                    } else {
                        example
                    };
                    path_vars.push(json!({
                        "key": name,
                        "value": val,
                        "description": desc
                    }));
                }
                _ => {}
            }
        }
    }

    (headers, queries, path_vars, has_idempotency)
}

fn default_path_var_value(name: &str, path_str: &str) -> String {
    if path_str.starts_with("/api/v1/products") && name == "id" {
        "{{product_id}}".to_owned()
    } else if path_str.starts_with("/api/v1/purchase-orders") && name == "id" {
        "{{purchase_order_id}}".to_owned()
    } else {
        "01930000-0000-7000-8000-000000000001".to_owned()
    }
}

fn scalar_to_string(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn build_postman_url(path_str: &str, queries: &[Value], path_vars: &[Value]) -> Value {
    let segments: Vec<String> = path_str
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            if let Some(var) = seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                format!(":{var}")
            } else {
                seg.to_owned()
            }
        })
        .collect();
    let postman_path = segments.join("/");
    let mut url = json!({
        "raw": format!("{{{{base_url}}}}/{postman_path}"),
        "host": ["{{base_url}}"],
        "path": segments
    });
    if !queries.is_empty() {
        url["query"] = Value::Array(queries.to_vec());
    }
    if !path_vars.is_empty() {
        url["variable"] = Value::Array(path_vars.to_vec());
    }
    url
}

fn build_postman_body(path_str: &str, op: &Map<String, Value>) -> Option<Value> {
    let content = op.get("requestBody")?.get("content")?.as_object()?;
    if content.contains_key("multipart/form-data") {
        return Some(json!({
            "mode": "formdata",
            "formdata": [
                {
                    "key": "file",
                    "type": "file",
                    "src": "",
                    "description": "Image JPEG, PNG ou WebP (max 2 Mio)"
                }
            ]
        }));
    }

    let json_media = content.get("application/json")?.as_object()?;
    let example = if path_str == "/api/v1/auth/login" {
        json!({
            "email": "{{demo_email}}",
            "password": "{{demo_password}}"
        })
    } else if path_str == "/api/v1/auth/refresh" || path_str == "/api/v1/auth/logout" {
        json!({
            "refresh_token": "{{refresh_token}}"
        })
    } else {
        json_media
            .get("example")
            .cloned()
            .unwrap_or_else(|| json!({}))
    };

    let raw = serde_json::to_string_pretty(&example).unwrap_or_else(|_| "{}".to_owned());
    Some(json!({
        "mode": "raw",
        "raw": raw,
        "options": {
            "raw": {
                "language": "json"
            }
        }
    }))
}

fn build_auth_override(op: &Map<String, Value>) -> Option<Value> {
    let security = op.get("security").and_then(Value::as_array)?;
    let has_public_empty = security
        .iter()
        .any(|item| item.as_object().is_some_and(Map::is_empty));
    let only_wave_sig = security.len() == 1
        && security[0]
            .as_object()
            .is_some_and(|obj| obj.contains_key("wave_signature"));
    if (has_public_empty && security.len() == 1) || only_wave_sig {
        Some(json!({ "type": "noauth" }))
    } else {
        None
    }
}

fn build_postman_events(path_str: &str, has_idempotency: bool) -> Vec<Value> {
    let mut events = Vec::new();

    if path_str == "/api/v1/webhooks/wave" {
        events.push(json!({
            "listen": "prerequest",
            "script": {
                "type": "text/javascript",
                "exec": [
                    "const secret = pm.variables.get('wave_webhook_secret') || '';",
                    "const rawBody = pm.request.body ? (pm.request.body.raw || '') : '';",
                    "const ts = Math.floor(Date.now() / 1000).toString();",
                    "const sig = CryptoJS.HmacSHA256(ts + rawBody, secret).toString(CryptoJS.enc.Hex);",
                    "pm.request.headers.upsert({ key: 'Wave-Signature', value: 't=' + ts + ',v1=' + sig });"
                ]
            }
        }));
    } else if has_idempotency {
        events.push(json!({
            "listen": "prerequest",
            "script": {
                "type": "text/javascript",
                "exec": [
                    "const existing = pm.request.headers.get('Idempotency-Key');",
                    "if (!existing || existing === '{{$guid}}') {",
                    "  pm.request.headers.upsert({ key: 'Idempotency-Key', value: pm.variables.replaceIn('{{$guid}}') });",
                    "}"
                ]
            }
        }));
    }

    if path_str == "/api/v1/auth/login" || path_str == "/api/v1/auth/refresh" {
        events.push(json!({
            "listen": "test",
            "script": {
                "type": "text/javascript",
                "exec": [
                    "if (pm.response.code >= 200 && pm.response.code < 300) {",
                    "  const data = pm.response.json();",
                    "  if (data && data.access_token) {",
                    "    pm.collectionVariables.set('access_token', data.access_token);",
                    "    if (pm.environment.name) { pm.environment.set('access_token', data.access_token); }",
                    "  }",
                    "  if (data && data.refresh_token) {",
                    "    pm.collectionVariables.set('refresh_token', data.refresh_token);",
                    "    if (pm.environment.name) { pm.environment.set('refresh_token', data.refresh_token); }",
                    "  }",
                    "}"
                ]
            }
        }));
    }

    events
}

fn build_postman_environment() -> Value {
    json!({
        "id": POSTMAN_ENV_ID,
        "name": "SunuStock Local (Exemple sans secrets)",
        "values": [
            { "key": "base_url", "value": "http://localhost:8080", "type": "default", "enabled": true },
            { "key": "access_token", "value": "", "type": "secret", "enabled": true },
            { "key": "refresh_token", "value": "", "type": "secret", "enabled": true },
            { "key": "demo_email", "value": "admin@exemple.sn", "type": "default", "enabled": true },
            { "key": "demo_password", "value": "CHANGE_ME_DEMO_PASSWORD", "type": "secret", "enabled": true },
            { "key": "wave_webhook_secret", "value": "CHANGE_ME_WAVE_WEBHOOK_SECRET", "type": "secret", "enabled": true },
            { "key": "warehouse_id", "value": "01930000-0000-7000-8100-000000000001", "type": "default", "enabled": true },
            { "key": "product_id", "value": "01930000-0000-7000-8400-000000000001", "type": "default", "enabled": true },
            { "key": "purchase_order_id", "value": "01930000-0000-7000-8200-000000000001", "type": "default", "enabled": true }
        ],
        "_postman_variable_scope": "environment"
    })
}
