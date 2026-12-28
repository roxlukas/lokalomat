//! The phone's streamed chat end to end (ADR 0046): a real gateway over TLS,
//! a fake model behind it, and the phone's client.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use http_body_util::Full;
use hyper::body::Bytes;
use lokalsi_api_gateway::api::{DecisionJobRequest, JobView, ModelOption, Turn, TurnToolCall};
use lokalsi_api_gateway::client::{self, ChatChunk, ClientError, Connection};
use lokalsi_api_gateway::keys::MemoryKeyStore;
use lokalsi_api_gateway::pairing::{DeviceIdentity, QrPayload};
use lokalsi_api_gateway::server::{
    ApiError, Backend, BoxFut, ChatPiece, Gateway, GatewayConfig, NoEvents, PairingState, TextSink,
};
use lokalsi_api_gateway::tls;
use lokalsi_core::db::Db;
use lokalsi_core::jobs::JobStatus;

#[derive(Clone, Copy)]
enum Script {
    /// Answers in these pieces.
    Pieces,
    /// Thinks first, then answers.
    Thinks,
    /// Starts the engine and loads the model first (ADR 0071).
    Loads,
    /// Fails before the first piece.
    FailEarly,
    /// Fails after two pieces.
    FailLate,
    /// Thinks until there is no room for the answer (ADR 0070).
    ThinksTooLong,
    /// Writes until somebody stops it.
    Endless,
    /// Cannot stream: the default `chat_stream` sends the whole answer.
    WholeOnly,
    /// Asks for the phone's tool when the phone sent tools (ADR 0051).
    Tools,
    /// Says how many images reached it (ADR 0054).
    Images,
}

struct Fake {
    script: Script,
    /// Set when the answer task was dropped (the model would stop).
    stopped: Arc<AtomicBool>,
}

struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Backend for Fake {
    fn modes(&self) -> Vec<String> {
        vec!["chat".into()]
    }

    fn models(&self, _mode: &str) -> Vec<ModelOption> {
        Vec::new()
    }

    fn chat(
        &self,
        _messages: Vec<Turn>,
        _model: Option<String>,
    ) -> BoxFut<'_, Result<(String, String), ApiError>> {
        Box::pin(async { Ok(("Cześć, świecie".to_owned(), "Fake".to_owned())) })
    }

    fn chat_stream(
        &self,
        messages: Vec<Turn>,
        model: Option<String>,
        tools: Vec<serde_json::Value>,
        mut sink: TextSink,
    ) -> BoxFut<'_, Result<String, ApiError>> {
        let script = self.script;
        let stopped = Arc::clone(&self.stopped);
        Box::pin(async move {
            match script {
                Script::WholeOnly => {
                    let (answer, name) = self.chat(messages, model).await?;
                    sink(ChatPiece::Text(answer));
                    Ok(name)
                }
                Script::Pieces => {
                    for piece in ["Cze", "ść, ", "świe", "cie"] {
                        sink(ChatPiece::Text(piece.into()));
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    Ok("Fake".into())
                }
                Script::Thinks => {
                    sink(ChatPiece::Thinking);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    sink(ChatPiece::Text("Odpowiedź".into()));
                    Ok("Fake".into())
                }
                Script::Loads => {
                    sink(ChatPiece::Status(JobStatus::Preparing));
                    sink(ChatPiece::Status(JobStatus::LoadingModel));
                    sink(ChatPiece::Status(JobStatus::Running));
                    sink(ChatPiece::Text("Gotowe".into()));
                    Ok("Fake".into())
                }
                Script::Tools => {
                    let name = tools[0]["function"]["name"]
                        .as_str()
                        .unwrap_or("?")
                        .to_owned();
                    let answered = messages.iter().any(|t| t.role == "tool");
                    if answered {
                        sink(ChatPiece::Text("Gotowe".into()));
                    } else {
                        sink(ChatPiece::ToolCall {
                            id: "c1".into(),
                            name,
                            arguments: r#"{"url":"https://x.pl"}"#.into(),
                        });
                    }
                    Ok("Fake".into())
                }
                Script::Images => {
                    let n: usize = messages.iter().map(|t| t.images.len()).sum();
                    sink(ChatPiece::Text(format!("obrazy: {n}")));
                    Ok("Fake".into())
                }
                Script::FailEarly => Err(ApiError::new(409, "no_model", "")),
                Script::FailLate => {
                    sink(ChatPiece::Text("a".into()));
                    sink(ChatPiece::Text("b".into()));
                    Err(ApiError::new(500, "engine_crashed", ""))
                }
                Script::ThinksTooLong => {
                    sink(ChatPiece::Thinking);
                    Err(ApiError::new(500, "answer_cut", ""))
                }
                Script::Endless => {
                    let _guard = SetOnDrop(stopped);
                    loop {
                        if !sink(ChatPiece::Text("x".into())) {
                            return Ok("Fake".into());
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
            }
        })
    }

    fn start_decision(&self, _: &str, _: DecisionJobRequest) -> Result<JobView, ApiError> {
        Err(ApiError::new(403, "expert_only", ""))
    }

    fn job(&self, _: &str, _: i64) -> Option<JobView> {
        None
    }

    fn cancel_job(&self, _: &str, _: i64) -> bool {
        false
    }
}

async fn paired(script: Script) -> (Gateway, Connection, Arc<AtomicBool>) {
    let stopped = Arc::new(AtomicBool::new(false));
    let (cert, key) = tls::generate().unwrap();
    let gateway = Gateway::start(
        GatewayConfig {
            bind: "127.0.0.1".parse().unwrap(),
            port: 0,
            advertise_host: "127.0.0.1".into(),
            computer_name: "Test".into(),
            version: "0".into(),
        },
        cert,
        key,
        Arc::new(Db::open_in_memory().unwrap()),
        Arc::new(MemoryKeyStore::default()),
        Arc::new(Fake {
            script,
            stopped: Arc::clone(&stopped),
        }),
        None,
        Arc::new(NoEvents),
    )
    .await
    .unwrap();
    let payload = QrPayload::parse(&gateway.begin_pairing().uri).unwrap();
    let pairing = tokio::spawn(async move {
        client::pair(&payload, &DeviceIdentity::generate(), "Telefon").await
    });
    loop {
        if gateway
            .pairing()
            .is_some_and(|p| p.state == PairingState::Confirm)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(gateway.confirm_pairing(true));
    let creds = pairing.await.unwrap().unwrap();
    (
        gateway,
        Connection::from_credentials(&creds).unwrap(),
        stopped,
    )
}

fn user(text: &str) -> Vec<Turn> {
    vec![Turn::text("user", text)]
}

async fn stream_chunks(conn: &Connection) -> (Vec<ChatChunk>, Result<(), ClientError>) {
    let mut chunks = Vec::new();
    let result = conn
        .chat_stream(user("hej"), None, Vec::new(), &mut |c| chunks.push(c))
        .await;
    (chunks, result)
}

/// Only the text pieces.
async fn stream(conn: &Connection) -> (Vec<String>, Result<(), ClientError>) {
    let (chunks, result) = stream_chunks(conn).await;
    let text = chunks
        .into_iter()
        .filter_map(|c| match c {
            ChatChunk::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    (text, result)
}

#[tokio::test]
async fn the_answer_arrives_piece_by_piece() {
    let (_gateway, conn, _) = paired(Script::Pieces).await;
    let (pieces, result) = stream(&conn).await;
    result.unwrap();
    assert_eq!(pieces, ["Cze", "ść, ", "świe", "cie"]);
    // The non-streaming call is the same as before.
    assert_eq!(
        conn.chat(user("hej"), None).await.unwrap(),
        "Cześć, świecie"
    );
}

#[tokio::test]
async fn a_computer_without_the_tool_proxy_has_no_tools() {
    let (_gateway, conn, _) = paired(Script::Pieces).await;
    assert!(conn.tools().await.unwrap().is_empty());
}

#[tokio::test]
async fn tools_go_both_ways() {
    let (_gateway, conn, _) = paired(Script::Tools).await;
    let tools = vec![serde_json::json!({
        "type": "function",
        "function": { "name": "web_fetch", "description": "", "parameters": {} },
    })];
    let mut chunks = Vec::new();
    conn.chat_stream(user("hej"), None, tools.clone(), &mut |c| chunks.push(c))
        .await
        .unwrap();
    assert_eq!(
        chunks,
        [ChatChunk::ToolCall {
            id: "c1".into(),
            name: "web_fetch".into(),
            arguments: r#"{"url":"https://x.pl"}"#.into(),
        }]
    );
    // The phone ran the tool and sends its result back.
    let mut turns = user("hej");
    turns.push(Turn {
        role: "assistant".into(),
        tool_calls: vec![TurnToolCall::new(
            "c1",
            "web_fetch",
            r#"{"url":"https://x.pl"}"#,
        )],
        ..Turn::default()
    });
    turns.push(Turn {
        role: "tool".into(),
        content: "{}".into(),
        tool_call_id: Some("c1".into()),
        ..Turn::default()
    });
    let mut chunks = Vec::new();
    conn.chat_stream(turns, None, tools, &mut |c| chunks.push(c))
        .await
        .unwrap();
    assert_eq!(chunks, [ChatChunk::Text("Gotowe".into())]);
}

#[tokio::test]
async fn the_phone_hears_that_the_model_thinks_before_the_answer() {
    let (_gateway, conn, _) = paired(Script::Thinks).await;
    let (chunks, result) = stream_chunks(&conn).await;
    result.unwrap();
    assert_eq!(
        chunks,
        [ChatChunk::Thinking, ChatChunk::Text("Odpowiedź".into())]
    );
}

#[tokio::test]
async fn the_phone_hears_what_the_computer_does_before_the_answer() {
    let (_gateway, conn, _) = paired(Script::Loads).await;
    let (chunks, result) = stream_chunks(&conn).await;
    result.unwrap();
    assert_eq!(
        chunks,
        [
            ChatChunk::Status("preparing".into()),
            ChatChunk::Status("loading_model".into()),
            ChatChunk::Status("running".into()),
            ChatChunk::Text("Gotowe".into()),
        ]
    );
}

#[tokio::test]
async fn a_backend_that_cannot_stream_answers_in_one_piece() {
    let (_gateway, conn, _) = paired(Script::WholeOnly).await;
    let (pieces, result) = stream(&conn).await;
    result.unwrap();
    assert_eq!(pieces, ["Cześć, świecie"]);
}

#[tokio::test]
async fn a_failure_before_the_first_piece_is_a_plain_error() {
    let (_gateway, conn, _) = paired(Script::FailEarly).await;
    let (pieces, result) = stream(&conn).await;
    assert!(pieces.is_empty());
    match result {
        Err(ClientError::Api { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (409, "no_model"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test]
async fn a_failure_in_the_middle_keeps_what_was_written() {
    let (_gateway, conn, _) = paired(Script::FailLate).await;
    let (pieces, result) = stream(&conn).await;
    assert_eq!(pieces, ["a", "b"]);
    match result {
        Err(ClientError::Api { code, .. }) => assert_eq!(code, "engine_crashed"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test]
async fn an_answer_without_room_names_the_reason() {
    let (_gateway, conn, _) = paired(Script::ThinksTooLong).await;
    let (chunks, result) = stream_chunks(&conn).await;
    assert_eq!(chunks, [ChatChunk::Thinking]);
    assert_eq!(result.unwrap_err().code(), "answer_cut");
}

#[tokio::test]
async fn dropping_the_call_stops_the_answer_on_the_computer() {
    let (_gateway, conn, stopped) = paired(Script::Endless).await;
    let mut seen = 0;
    // The phone presses stop: the call is dropped after a few pieces.
    let _ = tokio::time::timeout(
        Duration::from_millis(300),
        conn.chat_stream(user("hej"), None, Vec::new(), &mut |_| seen += 1),
    )
    .await;
    assert!(seen > 0, "nothing arrived before stop");
    for _ in 0..100 {
        if stopped.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the computer kept writing after the phone left");
}

/// A computer from before ADR 0046: it ignores `stream` and answers with JSON.
#[tokio::test]
async fn an_older_computer_that_does_not_stream_still_works() {
    let (cert, key) = tls::generate().unwrap();
    let fingerprint = tls::fingerprint(&cert);
    let acceptor = tokio_rustls::TlsAcceptor::from(tls::server_config(cert, key).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let tls = acceptor.accept(tcp).await.unwrap();
                let svc = hyper::service::service_fn(|_req| async {
                    let body = r#"{"object":"chat.completion","model":"Old","choices":[{"index":0,"message":{"role":"assistant","content":"Stara odpowiedź"},"finish_reason":"stop"}]}"#;
                    Ok::<_, Infallible>(
                        hyper::Response::builder()
                            .header("content-type", "application/json")
                            .body(Full::new(Bytes::from(body)))
                            .unwrap(),
                    )
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(tls), svc)
                    .await;
            });
        }
    });
    let conn = Connection::unauthenticated("127.0.0.1", port, fingerprint);
    let (pieces, result) = stream(&conn).await;
    result.unwrap();
    assert_eq!(pieces, ["Stara odpowiedź"]);
}

/// Without a Pro extension the computer says it is the free edition, so the
/// phone greys out the tabs it does not have.
#[tokio::test]
async fn a_computer_without_extension_says_it_is_free() {
    let (_gateway, conn, _) = paired(Script::Pieces).await;
    assert!(conn.info().await.unwrap().free);
}

fn png_uri(bytes: usize) -> String {
    use base64::Engine as _;
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.resize(bytes, 0);
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

async fn send_images(conn: &Connection, images: Vec<String>) -> (String, Result<(), ClientError>) {
    let turn = Turn {
        images,
        ..Turn::text("user", "Co to?")
    };
    let mut text = String::new();
    let result = conn
        .chat_stream(vec![turn], None, Vec::new(), &mut |c| {
            if let ChatChunk::Text(t) = c {
                text.push_str(&t);
            }
        })
        .await;
    (text, result)
}

#[tokio::test]
async fn images_reach_the_computer_even_above_two_megabytes() {
    let (_gateway, conn, _) = paired(Script::Images).await;
    let (text, result) = send_images(&conn, vec![png_uri(3 * 1024 * 1024)]).await;
    result.unwrap();
    assert_eq!(text, "obrazy: 1");
}

#[tokio::test]
async fn something_that_is_not_an_image_is_refused() {
    let (_gateway, conn, _) = paired(Script::Images).await;
    let fake = format!(
        "data:image/png;base64,{}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"<svg/>")
    );
    let (text, result) = send_images(&conn, vec![fake]).await;
    assert!(text.is_empty());
    match result {
        Err(ClientError::Api { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (400, "image_unsupported"));
        }
        other => panic!("unexpected: {other:?}"),
    }
    let five = vec![png_uri(100); 5];
    assert!(matches!(
        send_images(&conn, five).await.1,
        Err(ClientError::Api { status: 400, .. })
    ));
}
