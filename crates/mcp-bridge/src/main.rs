//! `lokalomat-mcp`: see the library docs. Reads JSON-RPC lines from stdin,
//! writes the answers to stdout, logs only to stderr.

use lokalsi_mcp_bridge::{Config, relay};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "lokalomat-mcp: stdio bridge to the local Lubito MCP server.\n\
             Set LOKALOMAT_API_KEY (an access key from Lubito > Serwer) and, if needed,\n\
             LOKALOMAT_URL (default {}).",
            lokalsi_mcp_bridge::DEFAULT_URL
        );
        return;
    }
    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("lokalomat-mcp: {e}");
            std::process::exit(2);
        }
    };
    // Long tool calls (images, songs) must not time out here.
    let http = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .expect("HTTP client");
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut out = tokio::io::stdout();
        while let Some(line) = rx.recv().await {
            if out.write_all(line.as_bytes()).await.is_err()
                || out.write_all(b"\n").await.is_err()
                || out.flush().await.is_err()
            {
                break;
            }
        }
    });
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut tasks = tokio::task::JoinSet::new();
    while let Ok(Some(line)) = lines.next_line().await {
        // Every message on its own task: a ping is answered while an image is made.
        let (config, http, tx) = (config.clone(), http.clone(), tx.clone());
        tasks.spawn(async move {
            for answer in relay(&line, &config, &http).await {
                let _ = tx.send(answer);
            }
        });
    }
    while tasks.join_next().await.is_some() {}
    drop(tx);
    let _ = writer.await;
}
