//! Models that run on the phone itself: the list for the UI, download, delete.
//! The model runs in the Kotlin plugin `tauri-plugin-localllm`; this layer only
//! manages the files (catalog and download live in `lokalsi-phone-models`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use lokalsi_phone_models::catalog::{Fit, PhoneCatalog, PhoneLicense};
use lokalsi_phone_models::download::{self, DownloadError};
use lokalsi_phone_models::storage;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::{AppState, MobileError, Res, err};

/// Running downloads by model id, so the UI can cancel them.
#[derive(Default)]
pub struct Downloads(Mutex<HashMap<String, CancellationToken>>);

impl Downloads {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancellationToken>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl From<DownloadError> for MobileError {
    fn from(e: DownloadError) -> Self {
        err(e.code(), e.to_string())
    }
}

#[derive(Debug, Serialize)]
pub struct PhoneModelView {
    id: String,
    name: String,
    publisher: String,
    description_pl: String,
    description_en: String,
    params_b: f32,
    languages: Vec<String>,
    license: PhoneLicense,
    size: u64,
    min_ram_mb: u64,
    recommended: bool,
    thinks: bool,
    vision: bool,
    fit: Option<Fit>,
    installed: bool,
    /// Bytes of an interrupted download (0 = none).
    partial_bytes: u64,
    downloading: bool,
}

#[derive(Debug, Serialize)]
pub struct PhoneModels {
    /// Total RAM of this phone (MB), when known.
    ram_mb: Option<u64>,
    models: Vec<PhoneModelView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    downloaded: u64,
    total: u64,
}

/// Texts of the download notification in the app's language (ADR 0048); the
/// percentage is added on the phone.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct NoticeTexts {
    /// "Pobieranie Gemma 4 E2B"
    title: String,
    cancel: String,
    /// Name of the notification channel in the system settings.
    channel: String,
}

/// Waits before resuming after a dropped connection (Wi-Fi gone while the phone
/// sleeps, a server hiccup); the `.part` file keeps what is already there.
const RETRY_WAITS_S: [u64; 5] = [3, 10, 30, 60, 120];

fn retryable(e: &DownloadError) -> bool {
    match e {
        DownloadError::Http(_) => true,
        DownloadError::Status(s) => *s >= 500 || *s == 429,
        _ => false,
    }
}

fn percent_of(downloaded: u64, total: u64) -> u8 {
    (downloaded.saturating_mul(100) / total.max(1)).min(100) as u8
}

/// Keeps the notification in step with the download and passes on a cancel pressed
/// there. Ends when the download drops `percent`'s sender.
#[cfg(target_os = "android")]
async fn notice_loop(
    app: AppHandle,
    id: String,
    texts: NoticeTexts,
    mut percent: watch::Receiver<u8>,
    cancel: CancellationToken,
) {
    use tauri_plugin_localllm::{DownloadNotice, LocalLlmExt};
    loop {
        let notice = DownloadNotice {
            id: id.clone(),
            title: texts.title.clone(),
            cancel: texts.cancel.clone(),
            channel: texts.channel.clone(),
            percent: *percent.borrow_and_update(),
        };
        match app.localllm().download_notice(&notice).await {
            Ok(true) => {
                tracing::info!(model = %id, "phone model download cancelled from the notification");
                cancel.cancel();
                return;
            }
            Ok(false) => {}
            Err(e) => {
                // Without the service the download still runs while the app is open.
                tracing::warn!(model = %id, error = %e, "download notification unavailable");
                return;
            }
        }
        // Also ask now and then without progress, so a cancel works on a stalled connection.
        tokio::select! {
            changed = percent.changed() => if changed.is_err() { return },
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
}

fn root(state: &AppState) -> PathBuf {
    state.phone_root.clone()
}

fn catalog() -> PhoneCatalog {
    PhoneCatalog::embedded()
}

#[tauri::command]
pub fn phone_models(state: State<'_, AppState>, downloads: State<'_, Downloads>) -> PhoneModels {
    let root = root(&state);
    let ram_mb = storage::total_ram_mb();
    let running = downloads.lock();
    let models = catalog()
        .models
        .into_iter()
        .map(|m| PhoneModelView {
            fit: ram_mb.map(|r| m.fit(r)),
            installed: storage::is_installed(&root, &m),
            partial_bytes: storage::partial_bytes(&root, &m),
            downloading: running.contains_key(&m.id),
            size: m.file.size,
            id: m.id,
            name: m.name,
            publisher: m.publisher,
            description_pl: m.description_pl,
            description_en: m.description_en,
            params_b: m.params_b,
            languages: m.languages,
            license: m.license,
            min_ram_mb: m.min_ram_mb,
            recommended: m.recommended,
            thinks: m.thinks,
            vision: m.vision,
        })
        .collect();
    PhoneModels { ram_mb, models }
}

/// Downloads a model (resumes an interrupted one). Progress goes to `on_progress`;
/// a cancel returns the code `download_cancelled`. With `notice`, an Android
/// foreground service shows the progress and keeps the download going while the
/// phone is locked or the app is in the background (ADR 0048).
#[tauri::command]
pub async fn phone_model_download(
    id: String,
    notice: Option<NoticeTexts>,
    on_progress: Channel<DownloadProgress>,
    app: AppHandle,
    state: State<'_, AppState>,
    downloads: State<'_, Downloads>,
) -> Res<()> {
    let catalog = catalog();
    let model = catalog
        .find(&id)
        .ok_or_else(|| err("model_unknown", "unknown model"))?;
    let cancel = {
        let mut running = downloads.lock();
        if running.contains_key(&id) {
            return Err(err("download_running", "already downloading"));
        }
        let token = CancellationToken::new();
        running.insert(id.clone(), token.clone());
        token
    };
    let root = root(&state);
    let dest = storage::model_path(&root, model);
    let total = model.file.size;

    // The notification starts now, while the app is in front (Android allows a
    // foreground service only then), before a long resume check of the .part file.
    let (percent_tx, percent_rx) =
        watch::channel(percent_of(storage::partial_bytes(&root, model), total));
    #[cfg(target_os = "android")]
    let notice_task = notice.map(|texts| {
        tauri::async_runtime::spawn(notice_loop(
            app.clone(),
            id.clone(),
            texts,
            percent_rx,
            cancel.clone(),
        ))
    });
    #[cfg(not(target_os = "android"))]
    let _ = (notice, percent_rx, &app);

    tracing::info!(model = %id, "phone model download started");
    let client = download::client();
    let mut attempt = 0;
    let result = loop {
        let available = storage::available_space(&root);
        let r = download::download(
            &client,
            &model.file.url(),
            &model.file,
            &dest,
            available,
            &cancel,
            |p| {
                let _ = on_progress.send(DownloadProgress {
                    downloaded: p.downloaded,
                    total: p.total,
                });
                let now = percent_of(p.downloaded, p.total);
                percent_tx.send_if_modified(|v| std::mem::replace(v, now) != now);
            },
        )
        .await;
        match r {
            Err(e) if retryable(&e) && attempt < RETRY_WAITS_S.len() && !cancel.is_cancelled() => {
                let wait = RETRY_WAITS_S[attempt];
                attempt += 1;
                tracing::warn!(
                    model = %id,
                    error = %e,
                    attempt,
                    wait_s = wait,
                    "phone model download interrupted, resuming from the part file"
                );
                tokio::select! {
                    _ = cancel.cancelled() => break Err(DownloadError::Cancelled),
                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                }
            }
            r => break r,
        }
    };
    drop(percent_tx);
    #[cfg(target_os = "android")]
    if let Some(task) = notice_task {
        use tauri_plugin_localllm::LocalLlmExt;
        let _ = task.await;
        if let Err(e) = app.localllm().download_stop(&id).await {
            tracing::warn!(model = %id, error = %e, "download notification did not close");
        }
    }
    downloads.lock().remove(&id);
    match &result {
        Ok(()) => {}
        Err(DownloadError::Cancelled) => {
            tracing::info!(model = %id, "phone model download cancelled")
        }
        Err(e) => tracing::warn!(model = %id, error = %e, "phone model download failed"),
    }
    Ok(result?)
}

#[tauri::command]
pub fn phone_model_cancel(id: String, downloads: State<'_, Downloads>) {
    if let Some(token) = downloads.lock().get(&id) {
        token.cancel();
    }
}

/// Deletes a model and any partial download. Refused while it is downloading.
#[tauri::command]
pub fn phone_model_delete(
    id: String,
    state: State<'_, AppState>,
    downloads: State<'_, Downloads>,
) -> Res<()> {
    if downloads.lock().contains_key(&id) {
        return Err(err("download_running", "downloading"));
    }
    let catalog = catalog();
    let model = catalog
        .find(&id)
        .ok_or_else(|| err("model_unknown", "unknown model"))?;
    storage::delete(&root(&state), model).map_err(|e| err("download_io", e.to_string()))
}

/// Path of an installed model, for the plugin's `load`.
#[tauri::command]
pub fn phone_model_path(id: String, state: State<'_, AppState>) -> Res<String> {
    let catalog = catalog();
    let model = catalog
        .find(&id)
        .ok_or_else(|| err("model_unknown", "unknown model"))?;
    let root = root(&state);
    if !storage::is_installed(&root, model) {
        return Err(err("model_not_installed", "not installed"));
    }
    Ok(storage::model_path(&root, model)
        .to_string_lossy()
        .into_owned())
}
