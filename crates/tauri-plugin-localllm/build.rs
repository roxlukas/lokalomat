// The commands are implemented in Kotlin (android/…/LocalLlmPlugin.kt); the page calls
// them as `plugin:localllm|<command>`. `check_permissions`/`request_permissions` ask for the download
// notification (ADR 0048); `downloadNotice`/`downloadStop` are called from Rust only.
const COMMANDS: &[&str] = &[
    "status",
    "load",
    "generate",
    "cancel",
    "unload",
    "check_permissions",
    "request_permissions",
];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
