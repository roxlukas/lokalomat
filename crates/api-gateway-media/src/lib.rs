//! Media parts of the local API: the phone's speech,
//! transcription, image, song and gallery routes ([`media_routes`]), the local
//! server's media endpoints and pipelines ([`media_server`]), the MCP server
//! ([`mcp_server`]), the phone's proxy to the computer's MCP tools ([`tool_proxy`]) and the
//! backends behind them ([`backend_media`]). They join the
//! free gateway through its `GatewayExtension` and `ServerExtension`.

pub mod backend_media;
pub mod mcp_server;
pub mod media_routes;
pub mod media_server;
mod thumbs;
pub mod tool_proxy;

pub use backend_media::{ConsentPrompt, MediaPhone, MediaServer};
