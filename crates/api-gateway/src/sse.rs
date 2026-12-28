//! The streamed answer of `POST /v1/chat/completions` with `"stream": true`
//! (ADR 0046): server-sent events with OpenAI-style chunks, so the same
//! shape works for the phone and for any OpenAI client.
//!
//! ```text
//! data: {"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"Hel"},"finish_reason":null}]}
//!
//! data: {"object":"chat.completion.chunk","model":"…","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}
//!
//! data: [DONE]
//! ```
//!
//! An error after the answer began is `data: {"error":"<code>","detail":"…"}`
//! (the stream then ends without `[DONE]`); an error before the first token
//! is an ordinary HTTP error.

use serde_json::{Value, json};

pub const CONTENT_TYPE: &str = "text/event-stream";

/// Says nothing new, only that the answer is still being written (ADR 0070).
/// A comment line: every SSE client skips it.
pub const KEEP_ALIVE: &str = ": keep-alive\n\n";

/// One piece of the answer.
pub fn text_event(text: &str) -> String {
    let chunk = json!({
        "object": "chat.completion.chunk",
        "choices": [{ "index": 0, "delta": { "content": text }, "finish_reason": null }],
    });
    format!("data: {chunk}\n\n")
}

/// The model reasons before it answers (once, before the first piece). The
/// reasoning itself is not sent; the extra `thinking` field is ignored by other
/// OpenAI clients.
pub fn thinking_event() -> String {
    let chunk = json!({
        "object": "chat.completion.chunk",
        "choices": [{ "index": 0, "delta": { "role": "assistant" }, "finish_reason": null }],
        "thinking": true,
    });
    format!("data: {chunk}\n\n")
}

/// What the computer does before the model answers: `preparing` (the engine starts),
/// `loading_model`, `running` (ADR 0071). Only for clients that asked (`status: true`).
pub fn status_event(status: &str) -> String {
    let chunk = json!({
        "object": "chat.completion.chunk",
        "choices": [{ "index": 0, "delta": {}, "finish_reason": null }],
        "status": status,
    });
    format!("data: {chunk}\n\n")
}

/// One whole tool call the model asks for (ADR 0051), as an OpenAI `tool_calls` delta.
pub fn tool_call_event(index: usize, id: &str, name: &str, arguments: &str) -> String {
    let chunk = json!({
        "object": "chat.completion.chunk",
        "choices": [{
            "index": 0,
            "delta": { "tool_calls": [{
                "index": index,
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": arguments },
            }] },
            "finish_reason": null,
        }],
    });
    format!("data: {chunk}\n\n")
}

/// The last chunk (names the model) and `[DONE]`.
pub fn finish_event(model: &str) -> String {
    finish_event_with(model, "stop")
}

/// [`finish_event`] with its reason: `stop`, or `tool_calls` when the phone must run tools.
pub fn finish_event_with(model: &str, reason: &str) -> String {
    let chunk = json!({
        "object": "chat.completion.chunk",
        "model": model,
        "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }],
    });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// The answer failed after it had begun.
pub fn error_event(code: &str, detail: &str) -> String {
    let body = json!({ "error": code, "detail": detail });
    format!("data: {body}\n\n")
}

/// What one event of the stream means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseItem {
    /// A piece of the answer.
    Text(String),
    /// The model is reasoning before it answers.
    Thinking,
    /// What the computer does before the answer (ADR 0071).
    Status(String),
    /// A whole tool call (ADR 0051).
    ToolCall {
        id: String,
        name: String,
        arguments: String,
    },
    /// The model that answered (the last chunk).
    Model(String),
    /// `[DONE]`: the answer is complete.
    Done,
    Error {
        code: String,
        detail: String,
    },
}

/// Cuts a byte stream into events. Bytes may arrive in any pieces, also in the
/// middle of a line or of a multi-byte character.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
}

impl SseParser {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseItem> {
        self.buf.extend_from_slice(bytes);
        let mut items = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\n', '\r']);
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            items.extend(parse_data(data.trim_start()));
        }
        items
    }
}

fn parse_data(data: &str) -> Vec<SseItem> {
    if data == "[DONE]" {
        return vec![SseItem::Done];
    }
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        return Vec::new();
    };
    if let Some(code) = v["error"].as_str() {
        return vec![SseItem::Error {
            code: code.to_owned(),
            detail: v["detail"].as_str().unwrap_or_default().to_owned(),
        }];
    }
    let mut items = Vec::new();
    if let Some(status) = v["status"].as_str() {
        items.push(SseItem::Status(status.to_owned()));
    }
    if v["thinking"].as_bool() == Some(true) {
        items.push(SseItem::Thinking);
    }
    if let Some(text) = v["choices"][0]["delta"]["content"]
        .as_str()
        .filter(|t| !t.is_empty())
    {
        items.push(SseItem::Text(text.to_owned()));
    }
    // Our computer sends each call whole, in one chunk.
    if let Some(calls) = v["choices"][0]["delta"]["tool_calls"].as_array() {
        for c in calls {
            let name = c["function"]["name"].as_str().unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            items.push(SseItem::ToolCall {
                id: c["id"].as_str().unwrap_or_default().to_owned(),
                name: name.to_owned(),
                arguments: c["function"]["arguments"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
    }
    if let Some(model) = v["model"].as_str().filter(|m| !m.is_empty()) {
        items.push(SseItem::Model(model.to_owned()));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(parser: &mut SseParser, bytes: &[u8]) -> Vec<SseItem> {
        parser.push(bytes)
    }

    #[test]
    fn tool_calls_round_trip() {
        let mut wire = String::new();
        wire.push_str(&text_event("Sprawdzam"));
        wire.push_str(&tool_call_event(
            0,
            "c1",
            "web_fetch",
            r#"{"url":"https://x.pl"}"#,
        ));
        wire.push_str(&finish_event_with("Qwen", "tool_calls"));
        let items = SseParser::default().push(wire.as_bytes());
        assert_eq!(
            items,
            vec![
                SseItem::Text("Sprawdzam".into()),
                SseItem::ToolCall {
                    id: "c1".into(),
                    name: "web_fetch".into(),
                    arguments: r#"{"url":"https://x.pl"}"#.into(),
                },
                SseItem::Model("Qwen".into()),
                SseItem::Done,
            ]
        );
    }

    #[test]
    fn a_whole_answer_round_trips() {
        let mut wire = String::new();
        wire.push_str(&status_event("loading_model"));
        wire.push_str(&thinking_event());
        wire.push_str(&text_event("Czes"));
        wire.push_str(&text_event("ć \"świat\"\n"));
        wire.push_str(&finish_event("Bielik"));
        let items = SseParser::default().push(wire.as_bytes());
        assert_eq!(
            items,
            vec![
                SseItem::Status("loading_model".into()),
                SseItem::Thinking,
                SseItem::Text("Czes".into()),
                SseItem::Text("ć \"świat\"\n".into()),
                SseItem::Model("Bielik".into()),
                SseItem::Done,
            ]
        );
    }

    #[test]
    fn bytes_may_be_split_anywhere() {
        let wire = format!("{}{}", text_event("zażółć"), finish_event("m"));
        let mut parser = SseParser::default();
        let mut items = Vec::new();
        // One byte at a time also splits the multi-byte letters.
        for b in wire.as_bytes() {
            items.extend(all(&mut parser, &[*b]));
        }
        assert_eq!(items[0], SseItem::Text("zażółć".into()));
        assert_eq!(items.last(), Some(&SseItem::Done));
    }

    #[test]
    fn crlf_comments_and_unknown_lines_are_ignored() {
        let mut parser = SseParser::default();
        let items = all(
            &mut parser,
            b": keep-alive\r\nevent: x\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\r\n\r\ndata:[DONE]\r\n",
        );
        assert_eq!(items, vec![SseItem::Text("a".into()), SseItem::Done]);
    }

    #[test]
    fn empty_deltas_and_garbage_give_nothing() {
        let mut parser = SseParser::default();
        let items = all(
            &mut parser,
            b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: not json\n\n",
        );
        assert!(items.is_empty());
    }

    #[test]
    fn errors_carry_their_code() {
        let items = SseParser::default().push(error_event("interrupted", "x").as_bytes());
        assert_eq!(
            items,
            vec![SseItem::Error {
                code: "interrupted".into(),
                detail: "x".into()
            }]
        );
    }
}
