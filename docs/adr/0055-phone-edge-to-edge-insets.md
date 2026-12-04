# ADR 0055: Phone edge to edge: insets from Android, not `env()`

- Status: proposed
- Date: 2026-12-04

## Context

Google Play gave two hints for 0.2.13 (versionCode 20130):

1. Apps that target SDK 35 or newer are always drawn edge to edge on Android 15+. They
   must handle the system bars and the camera cut-out.
2. The app uses APIs that Android 15 deprecates for edge to edge:
   `Window.setStatusBarColor`, `Window.setNavigationBarColor` and
   `LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES`, in `b70.b`, `d70.b` and `m1.m`.

The R8 mapping of that build gives the real names:

| Play  | Class                                                                  |
|-------|------------------------------------------------------------------------|
| b70.b | `androidx.activity.EdgeToEdgeApi26.setUp`                              |
| d70.b | `androidx.activity.EdgeToEdgeApi29.setUp`                              |
| m1.m  | an R8 API outline (`…$$ExternalSyntheticApiModelOutline0`) of the same code |

All three come from `enableEdgeToEdge()` in `MainActivity`. Our code, Tauri and the
plugins call none of these APIs. The newest `androidx.activity` (1.13.0) still calls them,
even on Android 15+, so a library update does not clear the hint.

The real problem lies elsewhere. The Android WebView reports no `env(safe-area-inset-*)`.
The top used a fixed 32px. The bottom (gesture bar or three buttons) and a cut-out on the
side in landscape were not handled at all.

## Decision

1. **Keep `enableEdgeToEdge()` and accept the deprecation hint.** It is the backward
   compatible path that Google recommends for Android 8–14 (`minSdk` 26). Writing our own
   version would need the same deprecated calls for those versions. The hint is a
   recommendation and does not block a release.
2. **`MainActivity` hands the insets to the page.** `SystemInsets.kt` listens for window
   insets on the WebView:
   - It reads the system bars plus the cut-out, converts them to CSS px (rounded up) and
     sets `--inset-top/right/bottom/left` on `<html>`.
   - It also stores them in `window.__lokalomatInsets`.
   - It sends them with `evaluateJavascript` for the open page, and as a document-start
     script (androidx.webkit) for every later page load.
   - It passes the insets on to the WebView. The keyboard stays with the WebView.
   - `ui/src/mobile/main.ts` applies `__lokalomatInsets` again if `<html>` did not exist
     yet when the script ran.
3. **The screens use `--safe-*`.** `mobile.css` defines
   `--safe-X = max(var(--inset-X, 0px), env(safe-area-inset-X, 0px))`. That way a WebView
   that one day reports `env()` itself still works.
   - The phone screens use `--safe-*` for the top, the bottom and, on full-screen layers,
     the sides.
   - `ArtifactViewer` (shared with the desktop) uses `var(--safe-X, env(...))`.
   - The 32px minimum at the top stays, in case the insets never arrive.

## Consequences

- Play keeps showing the deprecation hint while `androidx.activity` makes those calls.
- In landscape the content no longer goes under the cut-out. The chat input and the tab
  bar sit above the gesture bar or the three buttons.
- If the WebView does not support document-start scripts, a reload gets the insets only at
  the next inset change.
