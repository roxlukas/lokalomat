//! Lokalomat Sonda desktop shell (ADR 0056): one command that runs the test
//! in `lokalomat-sonda-core` and streams the steps to the window. No network,
//! no updater, no settings.

use std::path::PathBuf;

use lokalomat_sonda::{Report, Step};
use tauri::ipc::Channel;

/// Log folder: `<local data>/Lokalomat Sonda/logs` (ADR 0056 §6).
fn log_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Lokalomat Sonda").join("logs"))
}

/// Normal logs (info); `--verbose` or `LOKALOMAT_SONDA_LOG=verbose` adds
/// debug lines (ADR 0004). Hardware facts only, nothing personal.
fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let verbose = std::env::args().any(|a| a == "--verbose")
        || std::env::var("LOKALOMAT_SONDA_LOG").is_ok_and(|v| v == "verbose");
    let level = if verbose { "debug" } else { "info" };
    let filter = tracing_subscriber::EnvFilter::new(format!(
        "{level},wgpu_core=warn,wgpu_hal=warn,naga=warn"
    ));
    let dir = log_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("sonda")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir)
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .init();
    Some(guard)
}

/// Runs the whole test off the UI thread; `on_step` gets each step.
#[tauri::command]
async fn run_check(on_step: Channel<Step>) -> Result<Report, String> {
    tauri::async_runtime::spawn_blocking(move || {
        lokalomat_sonda::run(&|step| {
            let _ = on_step.send(step);
        })
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "sonda: test failed");
        e.to_string()
    })
}

pub fn run() {
    let _guard = init_logging();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "Lokalomat Sonda started"
    );
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![run_check])
        .run(tauri::generate_context!())
        .expect("error while running Lokalomat Sonda");
}
