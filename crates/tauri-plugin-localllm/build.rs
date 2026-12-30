// The commands are implemented in Kotlin (android/…/LocalLlmPlugin.kt); the page calls
// them as `plugin:localllm|<command>`. `check_permissions`/`request_permissions` ask for the download
// notification (ADR 0048); `print_pdf` saves an artifact as PDF (ADR 0049);
// `downloadNotice`/`downloadStop` are called from Rust only.
const COMMANDS: &[&str] = &[
    "status",
    "load",
    "generate",
    "cancel",
    "unload",
    "check_permissions",
    "request_permissions",
    "print_pdf",
    // A page with scripts in the sealed player (ADR 0073).
    "run_artifact",
    // The page's result of a tool the model called (ADR 0050).
    "tool_result",
    // What was shared with "Podsumuj w lokalnym AI" (ADR 0054).
    "take_shared",
];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
