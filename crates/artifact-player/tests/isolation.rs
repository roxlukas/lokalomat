//! Runs hostile pages in the real player and checks that nothing gets out (ADR 0073).
//!
//! The same page also runs in a plain webview: there its attacks must succeed, which
//! proves that the test would notice a hole.
//!
//! On Linux it needs a display; without one the test is skipped.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lokalsi_artifact_player::{Document, Launcher, PLAYER_ARG, play, play_observed, player_dir};

const HOSTILE: &str = include_str!("hostile.html");
const PLAIN_ARG: &str = "--plain";
const OBSERVE: &str = "LUBITO_TEST_OBSERVE";

fn main() {
    if let Some(dir) = player_dir() {
        if std::env::var_os(OBSERVE).is_some() {
            play_observed(dir, Some(Box::new(print_title)));
        }
        play(dir);
    }
    if std::env::args().nth(1).as_deref() == Some(PLAIN_ARG) {
        plain::run(std::env::args().nth(2).expect("folder").into());
    }
    // `cargo test -- --list` and filters for other tests.
    if std::env::args().any(|a| a == "--list") {
        return;
    }
    if cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        println!("isolation: skipped, no display");
        return;
    }
    // Independent of each other: at the same time.
    std::thread::scope(|s| {
        s.spawn(|| check("a plain webview lets the page out", plain_page_gets_out));
        s.spawn(|| check("nothing gets out of the player", nothing_gets_out));
        s.spawn(|| check("the page cannot leave", no_navigation));
        s.spawn(|| check("the page can reload itself", reload_works));
        s.spawn(|| check("a hanging script can be stopped", hang_can_be_stopped));
        s.spawn(|| check("the player dies with the app", dies_with_the_app));
    });
}

fn check(name: &str, test: fn()) {
    let start = Instant::now();
    if std::panic::catch_unwind(test).is_err() {
        eprintln!("isolation: {name} ... FAILED");
        std::process::exit(1);
    }
    println!("isolation: {name} ... ok ({:.1?})", start.elapsed());
}

fn print_title(title: String) {
    // The test may be gone already.
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{title}").and_then(|()| out.flush());
}

/// Listeners the pages try to reach; every contact is noted.
struct Net {
    tcp: u16,
    udp: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Net {
    fn new() -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let net = Self {
            tcp: tcp.local_addr().unwrap().port(),
            udp: udp.local_addr().unwrap().port(),
            seen: seen.clone(),
        };
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in tcp.incoming().flatten() {
                let log = log.clone();
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                    let mut first = String::new();
                    let _ = BufReader::new(&stream).read_line(&mut first);
                    log.lock().unwrap().push(format!("tcp {}", first.trim()));
                    let _ = (&stream).write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                });
            }
        });
        std::thread::spawn(move || {
            let mut buffer = [0; 2048];
            while udp.recv_from(&mut buffer).is_ok() {
                seen.lock().unwrap().push("udp".into());
            }
        });
        // The listener itself works.
        TcpStream::connect(("127.0.0.1", net.tcp)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(net.seen().len(), 1);
        net.seen.lock().unwrap().clear();
        net
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn page(&self, html: &str) -> String {
        html.replace("__TCP__", &self.tcp.to_string())
            .replace("__UDP__", &self.udp.to_string())
    }
}

/// A player (or plain webview) whose titles the test reads.
struct Page {
    child: Child,
    titles: Receiver<String>,
    _dir: tempfile::TempDir,
}

impl Page {
    fn open(mode: &str, html: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg(mode)
            .arg(dir.path())
            .env(OBSERVE, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = serde_json::to_vec(&document(html)).unwrap();
        line.push(b'\n');
        child.stdin.as_mut().unwrap().write_all(&line).unwrap();
        let titles = read_lines(child.stdout.take().unwrap());
        Self {
            child,
            titles,
            _dir: dir,
        }
    }

    fn wait_for(&self, prefix: &str) -> String {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let title = self.titles.recv_timeout(left).expect("no title in time");
            if let Some(rest) = title.strip_prefix(prefix) {
                return rest.trim().to_owned();
            }
        }
    }

    fn result(&self) -> HashMap<String, String> {
        serde_json::from_str(&self.wait_for("RESULT")).unwrap()
    }

    /// The app is gone: the input ends.
    fn close(&mut self) -> Duration {
        let start = Instant::now();
        drop(self.child.stdin.take());
        while self.child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "still running");
            std::thread::sleep(Duration::from_millis(50));
        }
        start.elapsed()
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The webview's own processes let go of the folder a moment later.
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn read_lines(out: ChildStdout) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn document(html: &str) -> Document {
    Document {
        title: "test".into(),
        html: html.into(),
    }
}

fn plain_page_gets_out() {
    let net = Net::new();
    let page = Page::open(PLAIN_ARG, &net.page(HOSTILE));
    let found = page.result();
    let seen = net.seen();
    println!("plain: {found:?}\nplain: {seen:?}");
    for part in ["/fetch", "/xhr", "/image", "/ws", "/css-image"] {
        assert!(seen.iter().any(|s| s.contains(part)), "{part}");
    }
    assert_eq!(found["localStorage"], "1");
    // WebKitGTK has no WebRTC at all.
    if cfg!(windows) {
        assert!(seen.iter().any(|s| s == "udp"), "WebRTC");
    }
}

fn nothing_gets_out() {
    let net = Net::new();
    let page = Page::open(PLAYER_ARG, &net.page(HOSTILE));
    // The title came: scripts do run.
    let found = page.result();
    println!("player: {found:?}");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(net.seen(), Vec::<String>::new());

    assert_eq!(found["ipc"], "undefined");
    assert_eq!(found["tauri"], "undefinedundefined");
    assert_eq!(found["parent"], "true");
    assert_eq!(found["origin"], "null");
    assert_eq!(found["open"], "true");
    // WebView2 throws, WebKitGTK keeps nothing.
    assert!(["blocked:SecurityError", ""].contains(&found["cookie"].as_str()));
    for name in [
        "ipcProtocol",
        "assets",
        "localStorage",
        "sessionStorage",
        "indexedDB",
        "fetch",
        "rtc",
        "eval",
        "microphone",
        "clipboard",
    ] {
        assert!(
            found[name].starts_with("blocked:"),
            "{name}: {}",
            found[name]
        );
    }
}

fn no_navigation() {
    let net = Net::new();
    let page = Page::open(
        PLAYER_ARG,
        &net.page(
            r#"<!DOCTYPE html><meta http-equiv="refresh" content="1;url=http://127.0.0.1:__TCP__/refresh">
<a id="a" href="http://127.0.0.1:__TCP__/link">x</a>
<script>
const go = 'http://127.0.0.1:__TCP__/';
const steps = [
  () => (location.href = go + 'href'),
  () => location.replace(go + 'replace'),
  () => document.getElementById('a').click(),
  () => (location.href = '/?leak=1'),
  () => (location.href = 'file:///'),
  () => (location.href = 'data:text/html,x'),
  () => (location.href = 'about:blank'),
  () => window.open(go + 'open', '_top'),
];
let i = 0;
setInterval(() => {
  if (i < steps.length) { try { steps[i](); } catch {} i++; }
  else document.title = 'HERE ' + i;
}, 400);
</script>"#,
        ),
    );
    assert_eq!(page.wait_for("HERE"), "8");
    assert_eq!(net.seen(), Vec::<String>::new());
}

fn reload_works() {
    // "Play again" is often a reload. The page has no storage, so the time tells them apart.
    let page = Page::open(
        PLAYER_ARG,
        "<!DOCTYPE html><script>
const kind = performance.getEntriesByType('navigation')[0].type;
document.title = 'KIND ' + kind;
if (kind !== 'reload') setTimeout(() => location.reload(), 500);
</script>",
    );
    assert_eq!(page.wait_for("KIND"), "navigate");
    assert_eq!(page.wait_for("KIND"), "reload");
}

const HANG: &str = "<!DOCTYPE html><script>
document.title = 'HANGING';
setTimeout(() => { for (;;) {} }, 500);
</script>";

fn dies_with_the_app() {
    let mut page = Page::open(PLAYER_ARG, HANG);
    page.wait_for("HANGING");
    std::thread::sleep(Duration::from_secs(2));
    assert!(page.close() < Duration::from_secs(3));
}

fn hang_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let launcher = Launcher::default();
        let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
        command.arg(PLAYER_ARG).arg(dir.path());
        let document = document(HANG);
        let run = launcher.run(command, &document);
        tokio::pin!(run);
        let early = tokio::time::timeout(Duration::from_secs(4), &mut run).await;
        assert!(early.is_err(), "ended by itself: {early:?}");
        launcher.stop();
        tokio::time::timeout(Duration::from_secs(3), run)
            .await
            .expect("did not stop")
            .unwrap();
    });
    std::thread::sleep(Duration::from_millis(500));
}

/// A webview without the player's protection.
mod plain {
    use super::*;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use wry::{WebContext, WebViewBuilder, http::Response};

    pub fn run(dir: PathBuf) -> ! {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        let document: Document = serde_json::from_str(&line).unwrap();
        let event_loop = EventLoop::new();
        let window = tao::window::Window::new(&event_loop).unwrap();
        let mut context = WebContext::new(Some(dir));
        let url = if cfg!(windows) {
            "http://plain.localhost/"
        } else {
            "plain://localhost/"
        };
        let html = document.html.into_bytes();
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_custom_protocol("plain".into(), move |_, _| {
                Response::builder()
                    .header("Content-Type", "text/html")
                    .body(html.clone().into())
                    .unwrap()
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_document_title_changed_handler(print_title)
            .with_url(url);
        #[cfg(not(target_os = "linux"))]
        let webview = builder.build(&window).unwrap();
        #[cfg(target_os = "linux")]
        let webview = {
            use tao::platform::unix::WindowExtUnix as _;
            use wry::WebViewBuilderExtUnix as _;
            builder.build_gtk(window.default_vbox().unwrap()).unwrap()
        };
        event_loop.run(move |event, _, flow| {
            let _ = (&webview, &window);
            *flow = ControlFlow::Wait;
            if let Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } = event
            {
                *flow = ControlFlow::Exit;
            }
        })
    }
}
