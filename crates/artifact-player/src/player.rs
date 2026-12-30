//! The player process: one window, one webview, nothing else.

use std::borrow::Cow;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::http::{Request, Response, StatusCode, header};
use wry::{NewWindowResponse, PermissionResponse, WebContext, WebViewBuilder};

use crate::{Document, PLAYER_ARG};

/// Policy of the page. It is a response header, so the page cannot get around it.
/// `sandbox` without `allow-same-origin` gives the page an origin of its own (no
/// storage, no cookies) and blocks forms, pop-ups, dialogs and downloads.
pub const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; \
    style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'; \
    frame-ancestors 'none'; webrtc 'block'; sandbox allow-scripts";

const SCHEME: &str = "artifact";

/// Address of the page: the webview asks us for it, it never reaches the network.
#[cfg(windows)]
const PAGE: &str = "http://artifact.localhost/";
#[cfg(not(windows))]
const PAGE: &str = "artifact://localhost/";

/// The second lock behind the CSP: no name resolves, every connection goes to a proxy
/// that does not exist (also for loopback) and WebRTC may not go around the proxy
/// (`--force-webrtc-ip-handling-policy`, the name often found, does nothing here).
#[cfg(windows)]
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --proxy-server=http://127.0.0.1:9 --proxy-bypass-list=<-loopback> \
    --host-resolver-rules=\"MAP * ~NOTFOUND\" \
    --webrtc-ip-handling-policy=disable_non_proxied_udp \
    --disable-background-networking --disable-component-update";

/// WebRTC is outside `default-src`, and engines ignore the `webrtc` directive. This runs
/// before the page's code in every frame; a page cannot reach a frame where it did not.
const NO_WEBRTC: &str = "for (const name of Object.getOwnPropertyNames(window)) \
    if (/^(webkit)?RTC/.test(name)) delete window[name];";

enum Signal {
    /// The app closed our input: it wants us gone, or it is gone itself.
    Quit,
}

/// The webview folder when this process was started as a player.
pub fn player_dir() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    (args.next()? == PLAYER_ARG).then(|| args.next().map(PathBuf::from))?
}

/// Shows the document from standard input until its window closes. Never returns.
pub fn play(data_dir: PathBuf) -> ! {
    play_observed(data_dir, None)
}

/// Gets each new `document.title` of the page.
pub type TitleObserver = Box<dyn Fn(String)>;

/// [`play`] for the isolation tests: `on_title` is the only way out of a sealed page.
/// The app never passes one.
#[doc(hidden)]
pub fn play_observed(data_dir: PathBuf, on_title: Option<TitleObserver>) -> ! {
    match run(data_dir, on_title) {
        Ok(never) => match never {},
        Err(e) => {
            eprintln!("artifact player: {e}");
            std::process::exit(1)
        }
    }
}

type AnyError = Box<dyn std::error::Error>;

fn run(
    data_dir: PathBuf,
    on_title: Option<TitleObserver>,
) -> Result<std::convert::Infallible, AnyError> {
    let mut input = BufReader::new(std::io::stdin());
    let mut line = String::new();
    input.read_line(&mut line)?;
    let document: Document = serde_json::from_str(&line)?;
    drop(line);

    let event_loop = EventLoopBuilder::<Signal>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut input.by_ref(), &mut std::io::sink());
        let _ = proxy.send_event(Signal::Quit);
        // The window thread does not run page code, but never depend on it to quit.
        std::thread::sleep(std::time::Duration::from_secs(1));
        std::process::exit(0);
    });

    let window = WindowBuilder::new()
        .with_title(window_title(&document.title))
        .with_inner_size(LogicalSize::new(900.0, 720.0))
        .with_min_inner_size(LogicalSize::new(320.0, 320.0))
        .build(&event_loop)?;

    let html = document.html.into_bytes();
    let mut context = WebContext::new(Some(data_dir));
    // No `with_ipc_handler`: there is nobody to talk to.
    let mut builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_incognito(true)
        .with_devtools(false)
        .with_clipboard(false)
        .with_general_autofill_enabled(false)
        .with_focused(true)
        .with_custom_protocol(SCHEME.into(), move |_, request| respond(&request, &html))
        .with_navigation_handler(|url| is_page(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_initialization_script(NO_WEBRTC)
        .with_url(PAGE);
    if let Some(on_title) = on_title {
        builder = builder.with_document_title_changed_handler(on_title);
    }

    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows as _;
        builder
            .with_additional_browser_args(BROWSER_ARGS)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
    };
    #[cfg(target_os = "linux")]
    let builder = builder.with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
        host: "127.0.0.1".into(),
        port: "9".into(),
    }));

    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window)?;
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix as _;
        use wry::WebViewBuilderExtUnix as _;
        builder.build_gtk(window.default_vbox().ok_or("window without a box")?)?
    };

    event_loop.run(move |event, _, control_flow| {
        // Both live as long as the loop.
        let _ = (&webview, &window);
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Signal::Quit)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => std::process::exit(0),
            _ => {}
        }
    })
}

/// The page itself, or nothing.
fn respond(request: &Request<Vec<u8>>, html: &[u8]) -> Response<Cow<'static, [u8]>> {
    let page = request.uri().path() == "/";
    let body = if page { html.to_vec() } else { Vec::new() };
    let mut response = Response::new(Cow::Owned(body));
    if !page {
        *response.status_mut() = StatusCode::NOT_FOUND;
    }
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    response
}

/// The page may load and reload itself ("play again"), nothing else.
fn is_page(url: &str) -> bool {
    url.split('#').next() == Some(PAGE)
}

/// One short line without control or direction characters; the model chose the title.
fn window_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(120)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(path: &str) -> Response<Cow<'static, [u8]>> {
        let request = Request::builder()
            .uri(format!("artifact://localhost{path}"))
            .body(Vec::new())
            .unwrap();
        respond(&request, b"<p>hi</p>")
    }

    #[test]
    fn the_page_comes_with_the_policy() {
        let response = get("/");
        assert_eq!(response.body().as_ref(), b"<p>hi</p>");
        assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], CSP);
        assert!(CSP.starts_with("default-src 'none'"));
        assert!(CSP.contains("sandbox allow-scripts"));
        for never in ["allow-same-origin", "unsafe-eval", "http", "blob:", "*"] {
            assert!(!CSP.contains(never), "{never}");
        }
    }

    /// The phone has its own copy in Kotlin.
    #[test]
    fn the_phone_uses_the_same_policy() {
        let kotlin = include_str!(
            "../../tauri-plugin-localllm/android/src/main/java/pl/lokalsi/localllm/ArtifactPlayActivity.kt"
        );
        let start = kotlin.find("const val CSP = ").expect("CSP in Kotlin");
        let line = &kotlin[start
            ..start
                + kotlin[start..]
                    .find("\n\n")
                    .or(kotlin[start..].find("\r\n\r\n"))
                    .unwrap()];
        let policy: String = line.split('"').skip(1).step_by(2).collect();
        assert_eq!(policy, CSP);
    }

    #[test]
    fn other_paths_are_empty() {
        let response = get("/other");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(response.body().is_empty());
        assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], CSP);
    }

    #[test]
    fn only_the_page_itself_loads() {
        assert!(is_page(PAGE));
        assert!(is_page(&format!("{PAGE}#level-2")));
        for url in [
            "https://example.com/",
            "http://127.0.0.1:1234/",
            "file:///C:/Windows/win.ini",
            "mailto:a@b.c",
            "about:blank",
            "data:text/html,x",
        ] {
            assert!(!is_page(url), "{url}");
        }
        assert!(!is_page(&format!("{PAGE}?leak=1")));
    }

    #[test]
    fn the_title_is_one_plain_line() {
        assert_eq!(window_title("Te\ntris\u{202e}"), "Tetris");
        assert_eq!(window_title(&"x".repeat(500)).len(), 120);
    }
}
