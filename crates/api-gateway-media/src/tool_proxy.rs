//! The computer's MCP tools for the paired phone (ADR 0051): `GET /v1/tools` lists
//! them, `POST /v1/tools/call` runs one. The phone asks the user before a tool with the
//! "Ask" policy; "Block" tools never reach it (the [`ToolHost`] leaves them out).

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use lokalsi_api_gateway::api::{ModelOption, RemoteTool, ToolCallRequest, ToolCallResult};
use lokalsi_api_gateway::server::{ApiError, DeviceId, GatewayExtension, json_body};
use lokalsi_engines::tools::{ToolDef, ToolHost};

/// Routes relative to `/v1`.
pub fn routes(host: Arc<dyn ToolHost>) -> Router {
    Router::new()
        .route("/tools", get(list))
        .route("/tools/call", post(call))
        .with_state(host)
}

/// A gateway extension plus the tool routes.
pub struct WithTools {
    pub inner: Arc<dyn GatewayExtension>,
    pub host: Arc<dyn ToolHost>,
}

impl GatewayExtension for WithTools {
    fn modes(&self) -> Vec<String> {
        self.inner.modes()
    }

    fn models(&self, mode: &str) -> Option<Vec<ModelOption>> {
        self.inner.models(mode)
    }

    fn routes(&self) -> Router {
        self.inner.routes().merge(routes(Arc::clone(&self.host)))
    }
}

fn remote_tool(d: ToolDef) -> RemoteTool {
    RemoteTool {
        name: d.function_name,
        description: d.description,
        parameters: d.parameters,
        ask: d.ask,
        remote: d.remote,
        server: d.server_name,
    }
}

async fn list(State(host): State<Arc<dyn ToolHost>>) -> Json<Vec<RemoteTool>> {
    let tools: Vec<RemoteTool> = host.tools().await.into_iter().map(remote_tool).collect();
    tracing::debug!(tools = tools.len(), "MCP tools listed for a phone");
    Json(tools)
}

async fn call(
    State(host): State<Arc<dyn ToolHost>>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    body: Bytes,
) -> Result<Json<ToolCallResult>, ApiError> {
    let req: ToolCallRequest = json_body(&body)?;
    let def = host
        .tools()
        .await
        .into_iter()
        .find(|d| d.function_name == req.name)
        .ok_or_else(|| ApiError::new(404, "not_found", "tool"))?;
    tracing::info!(device = %device, server = %def.server_name, tool = %def.tool, "phone calls an MCP tool");
    let (text, is_error) = host
        .call(&def, req.arguments)
        .await
        .map_err(|e| ApiError::new(502, "tool_failed", e))?;
    Ok(Json(ToolCallResult { text, is_error }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalsi_engines::tools::BoxFuture;

    struct Fake;

    impl ToolHost for Fake {
        fn tools(&self) -> BoxFuture<'_, Vec<ToolDef>> {
            Box::pin(async {
                vec![ToolDef {
                    function_name: "grafana__search".into(),
                    server_id: 1,
                    server_name: "Grafana".into(),
                    tool: "search".into(),
                    description: "Search".into(),
                    parameters: serde_json::json!({}),
                    ask: true,
                    remote: false,
                }]
            })
        }

        fn call<'a>(
            &'a self,
            def: &'a ToolDef,
            arguments: serde_json::Value,
        ) -> BoxFuture<'a, Result<(String, bool), String>> {
            Box::pin(async move { Ok((format!("{} {arguments}", def.tool), false)) })
        }

        fn remember_allow(&self, _def: &ToolDef) {}
    }

    fn host() -> Arc<dyn ToolHost> {
        Arc::new(Fake)
    }

    #[tokio::test]
    async fn lists_tools_with_their_consent_flag() {
        let Json(tools) = list(State(host())).await;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "grafana__search");
        assert!(tools[0].ask);
        assert_eq!(tools[0].server, "Grafana");
    }

    #[tokio::test]
    async fn runs_a_known_tool_and_refuses_an_unknown_one() {
        let device = Extension(DeviceId("phone".into()));
        let body = Bytes::from(r#"{"name":"grafana__search","arguments":{"q":"cpu"}}"#);
        let Json(r) = call(State(host()), device.clone(), body).await.unwrap();
        assert_eq!(r.text, r#"search {"q":"cpu"}"#);
        assert!(!r.is_error);
        let body = Bytes::from(r#"{"name":"other__x","arguments":{}}"#);
        let err = call(State(host()), device, body).await.unwrap_err();
        assert_eq!(err.status, 404);
    }
}
