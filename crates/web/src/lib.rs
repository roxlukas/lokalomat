//! `web_fetch` for the chat models (ADR 0050, 0051): one public page as text. The phone
//! turns the HTML into Markdown in its page; the computer uses [`markdown::page_to_markdown`].

pub mod fetch;
pub mod markdown;

pub use fetch::{MAX_BYTES, Page, WebError, fetch, is_public};

/// The most of a page a model gets: about 2–3 thousand tokens.
pub const MAX_CHARS: usize = 8_000;

/// About a quarter of the context window (a token is roughly 3–4 characters), so the tool
/// descriptions, the chat and the answer still fit; same rule as the phone's `webChars`.
pub fn chars_for_context(context_tokens: Option<u32>) -> usize {
    let ctx = f64::from(context_tokens.unwrap_or(4096));
    ((ctx * 0.9).round() as usize).clamp(2_000, MAX_CHARS)
}

/// What the model gets from `web_fetch`, as JSON text: `{url, content, truncated}` or
/// `{error, code}`. Never an `Err`: a failure is something the model can react to.
pub async fn fetch_for_model(url: &str, limit: usize) -> String {
    let mut url = url.trim().to_owned();
    if url.is_empty() {
        return serde_json::json!({ "error": "url is empty" }).to_string();
    }
    if !url.contains("://") {
        url = format!("https://{url}");
    }
    let page = match fetch(&url).await {
        Ok(p) => p,
        Err(e) => {
            return serde_json::json!({ "error": e.to_string(), "code": e.code() }).to_string();
        }
    };
    let html = page.content_type.contains("html")
        || page.content_type.contains("xml")
        || page.body.trim_start().get(..15).is_some_and(|s| {
            s.to_ascii_lowercase().starts_with("<!doctype")
                || s.to_ascii_lowercase().starts_with("<html")
        });
    let text = if html {
        markdown::page_to_markdown(&page.body, &page.url)
    } else {
        page.body.clone()
    };
    let (content, cut) = cut_chars(&text, limit);
    serde_json::json!({
        "url": page.url,
        "content": if cut { format!("{content}\n…") } else { content.to_owned() },
        "truncated": cut || page.truncated,
    })
    .to_string()
}

fn cut_chars(text: &str, limit: usize) -> (&str, bool) {
    match text.char_indices().nth(limit) {
        Some((at, _)) => (&text[..at], true),
        None => (text, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_size_follows_the_context() {
        assert_eq!(chars_for_context(None), 3686);
        assert_eq!(chars_for_context(Some(32_768)), MAX_CHARS);
        assert_eq!(chars_for_context(Some(1024)), 2_000);
    }

    #[tokio::test]
    async fn failures_are_json_for_the_model() {
        let v: serde_json::Value =
            serde_json::from_str(&fetch_for_model("http://192.168.1.1/", 100).await).unwrap();
        assert_eq!(v["code"], "web_blocked");
        let v: serde_json::Value = serde_json::from_str(&fetch_for_model("", 100).await).unwrap();
        assert_eq!(v["error"], "url is empty");
    }

    #[test]
    fn cuts_on_characters() {
        assert_eq!(cut_chars("żółw", 2), ("żó", true));
        assert_eq!(cut_chars("ab", 5), ("ab", false));
    }
}

#[cfg(test)]
mod live {
    /// `cargo test -p lokalsi-web live_markdown -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_markdown() {
        let v: serde_json::Value =
            serde_json::from_str(&super::fetch_for_model("aitransformation.pl", 3686).await)
                .unwrap();
        println!("{}", v["content"].as_str().unwrap_or(""));
        assert!(v["content"].as_str().unwrap().len() > 500);
    }
}
