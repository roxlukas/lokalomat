# ADR 0045: Android package name `pl.aitransformation.lokalomat`

- Status: accepted
- Date: 2026-12-01

## Context

The phone app (ADR 0020) was created as `pl.lokalsi.mobile`, after the old
product name. Google Play ties an app to its package name for good: once the
first bundle is uploaded, the name can never change. The app had not been
uploaded yet (ADR 0040), so this was the last moment to pick the final one.

## Decision

- The Android package name (`identifier` in `apps/mobile/src-tauri/tauri.conf.json`,
  `namespace` and `applicationId` in `gen/android/app/build.gradle.kts`) is
  `pl.aitransformation.lokalomat`: the owner's domain plus the product name
  (ADR 0019).
- `MainActivity.kt` and the generated Gradle `buildSrc` sources move to the
  matching `pl/aitransformation/lokalomat` folders; the launcher aliases in
  `src/launcher.rs` use the new namespace.
- Everything else keeps the old technical ids, as ADR 0019 says: crate names,
  `lokalsi.mobile.*` localStorage keys, the desktop app home.

## Consequences

- Android sees a new app. A phone with the old debug build keeps it next to the
  new one; uninstall it by hand (`adb uninstall pl.lokalsi.mobile`). Pairing and
  on-phone models are not carried over.
- Tauri bakes the package name into the JNI glue of the `tauri`/`wry` crates.
  After the switch run `cargo clean -p tauri -p wry --target aarch64-linux-android`
  once, or the app crashes at start with a missing class.
