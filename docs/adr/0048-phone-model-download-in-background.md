# ADR 0048: Phone model download keeps going in the background

- Status: accepted (owner asked for it on 2026-12-02)
- Date: 2026-12-02

## Context

The phone downloads its own chat model (2.4–3.4 GB, ADR 0038) in Rust
(`crates/phone-models`, `phone_model_download`). When the phone locks or the user
switches apps, Android freezes the cached process and the download stops; on Wi-Fi the
radio may also sleep. Other apps (Play Store, Edge Gallery) keep downloading with an
ongoing notification that shows the percentage and a cancel button.

## Decision

1. **Foreground service in the `localllm` plugin.** `DownloadService.kt` (type
   `dataSync`) runs while a model downloads. It does not download anything itself: the
   Rust download runs in the same process, and the service keeps that process out of the
   freezer, holds a partial wake lock (max 6 h) and a Wi-Fi lock, and shows the
   notification "Pobieranie Gemma 4 E2B – 84%" with a progress bar and "Anuluj". Tapping
   the notification opens the app. No new plugin crate: the download belongs to the
   on-phone model, and one Kotlin module is less build set-up.
2. **Rust drives it.** The plugin keeps its `PluginHandle`; `LocalLlmExt::localllm()`
   gives `download_notice` / `download_stop` (`run_mobile_plugin_async`). The download
   command starts the notification at once (Android lets an app start a foreground
   service only while it is in front, and the resume check of a big `.part` file can take
   seconds), then updates it on every whole percent and at least every 2 s.
3. **Cancel from the notification** is recorded in the service; every update answers
   `cancelled`, and Rust cancels the token as if the app's own Cancel was pressed. The
   `.part` file stays, as with any cancel.
4. **Texts** come from the page through `t()` (`mobile.local.notifyTitle`,
   `notifyChannel`, `common.cancel`), so the notification follows the app's language and
   not the system's. No Android string resources.
5. **Permission.** Android 13+ needs `POST_NOTIFICATIONS`; the page asks once
   (`check_permissions` / `request_permissions` of the plugin, alias `notifications`)
   before a download. A "no" does not block anything: the service still runs, only the
   notification is hidden (Android lists the app under active apps).
6. **Resume.** A dropped connection (network error, HTTP 5xx/429) resumes from the
   `.part` file after 3, 10, 30, 60 and 120 s before it gives up. The service uses
   `START_NOT_STICKY`: after the process dies the user resumes from the app, which already
   offers "Wznów" for a `.part` file. Android 15+ stops a `dataSync` service after 6 h a
   day (`onTimeout`); the download is then cancelled and can be resumed the same way.
7. **Back in the app.** The model list shows a running download even when the screen was
   reopened (it polls `phone_models` until it ends), with a line saying the phone may be
   locked.

## Consequences

- New manifest permissions from the plugin: `FOREGROUND_SERVICE`,
  `FOREGROUND_SERVICE_DATA_SYNC`, `POST_NOTIFICATIONS`, `WAKE_LOCK`, `ACCESS_WIFI_STATE`.
  Google Play asks for a declaration of the `dataSync` foreground service type (video of
  the download notification) at the next release.
- Google may later want user-initiated data transfer jobs instead of `dataSync` for
  downloads; switching would move the download loop into a `JobService` and is left for
  then.
- The Pro edition gets this through the `vendor/lokalomat` bump; no Pro code changes.
