//! Chat model that runs on the phone itself (Android only, LiteRT-LM).
//!
//! The work is done by the Kotlin plugin `pl.lokalsi.localllm.LocalLlmPlugin`;
//! this crate registers it and gives the Rust side the download notification
//! (`DownloadService.kt`, ADR 0048). On other platforms the plugin does nothing.

use serde::{Deserialize, Serialize};
use tauri::{
    Manager, Runtime,
    plugin::{Builder, TauriPlugin},
};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "pl.lokalsi.localllm";

/// One update of the ongoing download notification ("Pobieranie Gemma 4 E2B – 84%").
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadNotice {
    /// Model id; one download at a time has the notification.
    pub id: String,
    /// "Pobieranie Gemma 4 E2B" – the percentage is added on the phone.
    pub title: String,
    /// Label of the cancel action.
    pub cancel: String,
    /// Name of the notification channel in the system settings.
    pub channel: String,
    pub percent: u8,
}

#[derive(Debug, Default, Deserialize)]
struct NoticeReply {
    #[serde(default)]
    cancelled: bool,
}

/// The Kotlin side of the plugin, for calls from Rust.
pub struct LocalLlm<R: Runtime> {
    #[cfg(target_os = "android")]
    handle: tauri::plugin::PluginHandle<R>,
    #[cfg(not(target_os = "android"))]
    _marker: std::marker::PhantomData<fn() -> R>,
}

impl<R: Runtime> LocalLlm<R> {
    /// Shows or updates the notification (the first call starts the foreground
    /// service). Returns true when the user pressed "Cancel" in the notification.
    pub async fn download_notice(&self, notice: &DownloadNotice) -> Result<bool, String> {
        #[cfg(target_os = "android")]
        {
            self.handle
                .run_mobile_plugin_async::<NoticeReply>("downloadNotice", notice)
                .await
                .map(|r| r.cancelled)
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (notice, NoticeReply::default().cancelled);
            Ok(false)
        }
    }

    /// The download ended: removes the notification and stops the service.
    pub async fn download_stop(&self, id: &str) -> Result<(), String> {
        #[cfg(target_os = "android")]
        {
            self.handle
                .run_mobile_plugin_async::<serde_json::Value>(
                    "downloadStop",
                    serde_json::json!({ "id": id }),
                )
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = id;
            Ok(())
        }
    }
}

/// Access to [`LocalLlm`] from the app.
pub trait LocalLlmExt<R: Runtime> {
    fn localllm(&self) -> &LocalLlm<R>;
}

impl<R: Runtime, T: Manager<R>> LocalLlmExt<R> for T {
    fn localllm(&self) -> &LocalLlm<R> {
        self.state::<LocalLlm<R>>().inner()
    }
}

/// Initializes the plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("localllm")
        .setup(|app, _api| {
            #[cfg(target_os = "android")]
            let handle = _api.register_android_plugin(PLUGIN_IDENTIFIER, "LocalLlmPlugin")?;
            app.manage(LocalLlm::<R> {
                #[cfg(target_os = "android")]
                handle,
                #[cfg(not(target_os = "android"))]
                _marker: std::marker::PhantomData,
            });
            Ok(())
        })
        .build()
}
