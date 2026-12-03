//! One page over HTTP(S), as text (ADR 0050, 0051). The safety rules live here: http and https only, no addresses on the phone itself or in
//! the local network (a model reading a hostile page must not reach the router or the
//! computer), a size limit and a time limit. URLs and page texts are never logged.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Serialize;

/// The most bytes read from one page; the rest is dropped (`truncated`).
pub const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Page {
    /// The address after redirects.
    pub url: String,
    pub content_type: String,
    pub body: String,
    pub truncated: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WebError {
    #[error("not an http or https address")]
    BadUrl,
    #[error("addresses in the local network are not allowed")]
    Blocked,
    #[error("the server answered {0}")]
    Status(u16),
    #[error("not a text page ({0})")]
    NotText(String),
    #[error("{0}")]
    Network(String),
}

impl WebError {
    /// Stable code for the page (`errors.*` there).
    pub fn code(&self) -> &'static str {
        match self {
            WebError::BadUrl => "web_bad_url",
            WebError::Blocked => "web_blocked",
            WebError::Status(_) => "web_status",
            WebError::NotText(_) => "web_not_text",
            WebError::Network(_) => "web_network",
        }
    }
}

/// True for an address on the public internet: not loopback, private, link-local,
/// carrier NAT, multicast, documentation or reserved.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || s[0] == 0x0064 && s[1] == 0xff9b) // NAT64 to an IPv4 we cannot check
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b)) // carrier NAT
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || a >= 240)
}

/// Resolves names as usual, then keeps only public addresses: a name that points into
/// the local network (or a redirect to one) fails to connect.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if addrs.is_empty() {
                return Err(
                    Box::new(std::io::Error::other(WebError::Blocked.to_string()))
                        as Box<dyn std::error::Error + Send + Sync>,
                );
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// Checks the scheme and an address written as an IP (those skip the resolver).
fn check_url(url: &reqwest::Url) -> Result<(), WebError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(WebError::BadUrl);
    }
    let host = url.host_str().ok_or(WebError::BadUrl)?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return if is_public(ip) {
            Ok(())
        } else {
            Err(WebError::Blocked)
        };
    }
    if host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost") {
        return Err(WebError::Blocked);
    }
    Ok(())
}

/// TLS with the `ring` provider and the bundled Mozilla roots: no OpenSSL (not buildable
/// for Android) and no platform verifier (which needs Android JNI set-up).
fn tls_config() -> rustls::ClientConfig {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    config
}

fn client() -> reqwest::Client {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("too many redirects")
        } else if check_url(attempt.url()).is_err() {
            attempt.error(WebError::Blocked.to_string())
        } else {
            attempt.follow()
        }
    });
    reqwest::Client::builder()
        .use_preconfigured_tls(tls_config())
        .user_agent(concat!("Lokalomat/", env!("CARGO_PKG_VERSION")))
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(policy)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25))
        .build()
        .expect("HTTP client configuration is valid")
}

fn is_text(content_type: &str) -> bool {
    let t = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    t.is_empty()
        || t.starts_with("text/")
        || t == "application/xhtml+xml"
        || t == "application/json"
        || t == "application/xml"
        || t.ends_with("+xml")
        || t.ends_with("+json")
}

/// Reads one page. The address is checked before and after every redirect.
pub async fn fetch(url: &str) -> Result<Page, WebError> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|_| WebError::BadUrl)?;
    check_url(&parsed)?;
    let mut resp = client().get(parsed).send().await.map_err(|e| {
        if format!("{e:?}").contains(&WebError::Blocked.to_string()) {
            WebError::Blocked
        } else {
            WebError::Network(e.without_url().to_string())
        }
    })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(WebError::Status(status.as_u16()));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    if !is_text(&content_type) {
        return Err(WebError::NotText(content_type));
    }
    let final_url = resp.url().to_string();
    let mut bytes = Vec::new();
    let mut truncated = false;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| WebError::Network(e.without_url().to_string()))?
    {
        let room = MAX_BYTES - bytes.len();
        if chunk.len() > room {
            bytes.extend_from_slice(&chunk[..room]);
            truncated = true;
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    tracing::info!(bytes = bytes.len(), truncated, "web_fetch read a page");
    Ok(Page {
        url: final_url,
        content_type,
        body: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.208",
            "172.16.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn text_types() {
        assert!(is_text("text/html; charset=utf-8"));
        assert!(is_text("application/json"));
        assert!(is_text("application/rss+xml"));
        assert!(!is_text("image/png"));
        assert!(!is_text("application/pdf"));
    }

    #[tokio::test]
    async fn refuses_local_and_odd_addresses() {
        assert_eq!(fetch("ftp://example.com/").await, Err(WebError::BadUrl));
        assert_eq!(fetch("not a url").await, Err(WebError::BadUrl));
        assert_eq!(fetch("http://127.0.0.1:1/").await, Err(WebError::Blocked));
        assert_eq!(fetch("http://[::1]/").await, Err(WebError::Blocked));
        assert_eq!(
            fetch("http://localhost:8080/").await,
            Err(WebError::Blocked)
        );
        assert_eq!(
            fetch("http://192.168.1.1/admin").await,
            Err(WebError::Blocked)
        );
    }

    #[tokio::test]
    async fn a_name_of_the_phone_itself_does_not_connect() {
        // `localhost.` with a dot skips the name check and goes through the resolver.
        let got = fetch("http://localhost.:9/").await;
        assert!(
            matches!(got, Err(WebError::Blocked) | Err(WebError::Network(_))),
            "{got:?}"
        );
    }
}

#[cfg(test)]
mod live {
    /// `cargo test -p lokalsi-web web_live -- --ignored`: a real page over HTTPS.
    #[tokio::test]
    #[ignore]
    async fn web_live_reads_a_page() {
        let page = super::fetch("https://example.com/").await.unwrap();
        assert!(page.content_type.starts_with("text/html"));
        assert!(page.body.contains("Example Domain"));
    }
}
