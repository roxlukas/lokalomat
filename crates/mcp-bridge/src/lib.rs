//! `lokalomat-mcp`: the stdio side of Lokalomat's MCP server (ADR 0033).
//!
//! MCP clients that start a server as a program (Claude Code, Claude Desktop,
//! Cursor...) talk JSON-RPC over stdin/stdout, one message per line. The
//! Lokalomat app serves the same protocol over HTTP (`POST /mcp`, same keys as
//! the OpenAI-compatible server), so this program only carries every line to
//! the app and the answer back. The app has to be running with its server on.
//!
//! Environment: `LOKALOMAT_API_KEY` (an access key from Lokalomat › Serwer) and
//! optionally `LOKALOMAT_URL` (default `http://127.0.0.1:47822`).

use serde_json::{Value, json};

pub const DEFAULT_URL: &str = "http://127.0.0.1:47822";

#[derive(Debug, Clone)]
pub struct Config {
    /// Address of the server without a path.
    pub url: String,
    pub key: String,
}

impl Config {
    pub fn new(url: Option<String>, key: String) -> Self {
        let url = url
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| DEFAULT_URL.to_owned());
        // `http://host:port/v1` as shown in the app also works.
        let url = url.strip_suffix("/v1").unwrap_or(&url).to_owned();
        Config { url, key }
    }

    pub fn from_env() -> Result<Self, String> {
        let key = std::env::var("LOKALOMAT_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
            .ok_or("LOKALOMAT_API_KEY is not set. Create a key in Lubito > Serwer.")?;
        Ok(Config::new(
            std::env::var("LOKALOMAT_URL").ok(),
            key.trim().to_owned(),
        ))
    }
}

fn error_line(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

/// The lines to write to stdout for one line read from stdin (none for
/// notifications).
pub async fn relay(line: &str, config: &Config, http: &reqwest::Client) -> Vec<String> {
    let line = line.trim();
    if line.is_empty() {
        return Vec::new();
    }
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return vec![error_line(Value::Null, -32700, "Not JSON.")];
    };
    // Requests carry an id; only they can be answered with an error.
    let ids: Vec<Value> = match &message {
        Value::Array(items) => items
            .iter()
            .filter(|m| m.get("method").is_some())
            .filter_map(|m| m.get("id").cloned())
            .collect(),
        m if m.get("method").is_some() => m.get("id").cloned().into_iter().collect(),
        _ => Vec::new(),
    };
    let fail = |code: i64, text: &str| -> Vec<String> {
        ids.iter()
            .map(|id| error_line(id.clone(), code, text))
            .collect()
    };
    let sent = http
        .post(format!("{}/mcp", config.url))
        .bearer_auth(&config.key)
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .body(line.to_owned())
        .send()
        .await;
    let resp = match sent {
        Ok(r) => r,
        Err(e) => {
            eprintln!("lokalomat-mcp: cannot reach {}: {e}", config.url);
            return fail(
                -32000,
                "Lubito does not answer. Start the app and switch on the server (Serwer).",
            );
        }
    };
    let status = resp.status();
    if status.as_u16() == 202 {
        return Vec::new();
    }
    if status.as_u16() == 401 {
        return fail(-32000, "Lubito refused the access key (LOKALOMAT_API_KEY).");
    }
    let is_stream = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.starts_with("text/event-stream"));
    let Ok(body) = resp.text().await else {
        return fail(-32000, "Lubito sent an unreadable answer.");
    };
    if is_stream {
        // Not used today; the data lines of an event stream are the messages.
        return body
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty())
            .collect();
    }
    match serde_json::from_str::<Value>(&body) {
        Ok(v) => vec![v.to_string()],
        Err(_) => fail(
            -32000,
            &format!("Lubito answered HTTP {} without JSON.", status.as_u16()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::{Json, Router};

    async fn server() -> String {
        let app = Router::new().route(
            "/mcp",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                if headers.get("authorization").and_then(|v| v.to_str().ok())
                    != Some("Bearer lk-x.y")
                {
                    return (StatusCode::UNAUTHORIZED, Json(json!({})));
                }
                if body.get("id").is_none() {
                    return (StatusCode::ACCEPTED, Json(Value::Null));
                }
                (
                    StatusCode::OK,
                    Json(json!({ "jsonrpc": "2.0", "id": body["id"], "result": {} })),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[test]
    fn the_url_is_normalised() {
        assert_eq!(Config::new(None, "k".into()).url, DEFAULT_URL);
        assert_eq!(
            Config::new(Some("http://127.0.0.1:1/v1/".into()), "k".into()).url,
            "http://127.0.0.1:1"
        );
        assert_eq!(Config::new(Some("  ".into()), "k".into()).url, DEFAULT_URL);
    }

    #[tokio::test]
    async fn requests_are_carried_and_failures_answered() {
        let http = reqwest::Client::new();
        let good = Config::new(Some(server().await), "lk-x.y".into());
        let out = relay(r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#, &good, &http).await;
        assert_eq!(out.len(), 1);
        assert_eq!(serde_json::from_str::<Value>(&out[0]).unwrap()["id"], 3);
        // Notifications get no answer.
        assert!(
            relay(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                &good,
                &http
            )
            .await
            .is_empty()
        );
        assert!(relay("   ", &good, &http).await.is_empty());
        // Garbage is answered with a parse error.
        let out = relay("{", &good, &http).await;
        assert!(out[0].contains("-32700"));
        // A wrong key is an error for that request.
        let bad = Config::new(Some(good.url.clone()), "lk-wrong".into());
        let out = relay(r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#, &bad, &http).await;
        assert!(out[0].contains("refused the access key") && out[0].contains("\"id\":4"));
        // An app that is not running too.
        let down = Config::new(Some("http://127.0.0.1:1".into()), "k".into());
        let out = relay(r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#, &down, &http).await;
        assert!(out[0].contains("does not answer"));
        // A failed notification stays silent.
        assert!(
            relay(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                &down,
                &http
            )
            .await
            .is_empty()
        );
    }
}
