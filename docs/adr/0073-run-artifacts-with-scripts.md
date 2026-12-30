# ADR 0073: Running an artifact that has a program

- Status: accepted (owner asked for it on 2026-12-28)
- Date: 2026-12-28

## Context

A model on the computer wrote a whole Tetris as an HTML artifact for the phone. It cannot
be played: the viewer shows HTML without scripts (ADR 0049), and the app's CSP would block
them too. The owner wants that to stay the default and a safe way to run such a document.

The code comes from a model that may have read hostile web pages, so it counts as hostile.
It must not reach Tauri IPC, app data, storage, files, the local network or the internet,
must not navigate or cover the app, and must not be able to freeze it.

What was found out:

- **A frame inside the app is not enough.** On Android, wry registers its IPC listener and
  its start scripts for the origin `*`, that is in every frame. Two WebViews of one process
  also share one renderer, so an endless loop in a frame, or in a second WebView, stops the
  app's own page.
- **A second Tauri window is not enough.** Each one gets the IPC handler, and a page with a
  local address may call the app's own commands: capabilities only limit plugin commands.
- **A CSP does not cover WebRTC.** `webrtc 'block'` is ignored: in WebView2 a page under
  `default-src 'none'` sent UDP packets to an address of its choice. The switch
  `--force-webrtc-ip-handling-policy` changes nothing there, `--webrtc-ip-handling-policy` does.

## Decision

1. **The default stays.** The viewer shows the page in `<iframe sandbox="">` and the CSP of
   both apps is unchanged. A page with a program has a bar "Ten dokument zawiera program."
   with the button "Uruchom". One click runs that version once. Nothing remembers the answer.
2. **The program runs in a separate process, the player.** It has one window with one bare
   webview and nothing of the app. Closing the player ends the process.
3. **The page gets a real CSP header** from an address that exists only in the player:
   `default-src 'none'`, inline scripts and styles, `data:` images, and `sandbox
   allow-scripts` without `allow-same-origin`. It has no origin, so no storage, cookies,
   forms, pop-ups, dialogs or downloads. It may only reload itself ("play again").
4. **The network is cut below the page too**, so the CSP is not the only lock.
5. **Computer** (`crates/artifact-player`): the app starts its own program file again with
   `--artifact-player`; `run_with` checks that before it loads anything, so Pro gets it as
   well. wry is used directly, without an IPC handler. The page comes through standard
   input, which then stays open: when it closes, also because the app crashed, the player
   quits. The webview has its own folder and is private (incognito). In WebView2 no name
   resolves, every connection goes to a proxy that does not exist, and WebRTC is off by the
   switch above and by removing its constructors in every frame. "Zatrzymaj", closing the
   viewer or choosing another version closes the player, by force after 2 seconds.
6. **Phone** (`ArtifactPlayActivity.kt`): an activity in the process `:artifact` with a
   plain `WebView` and its own data folder. `<processes>` in the manifest denies that process
   the `INTERNET` permission, so Android itself refuses every socket. This needs Android 11;
   older versions get a message instead of a weaker player. The bar with the title and ✕ is
   native and works while the page hangs.
7. **Help for the page, not protection** (`runnable.ts`): `localStorage` throws in a page
   without an origin, which stops many games, so the page gets one in memory. A page that
   loads scripts or styles from the internet says that it may not work.

## Consequences

- Best scores are gone when the player closes. Charts that load a library from a CDN do not
  work; the model has to write the code into the page.
- `eval`, web workers, sound files, web fonts and `alert()` do not work.
- On the computer the program opens in a window of its own, not in the panel.
- The first start takes a second or two, because a new webview starts.
- `crates/artifact-player/tests/isolation.rs` runs a hostile page in the real player on each
  `cargo test`, and in an open webview as a control, where the same attacks must succeed.
  It opens windows for a moment. Without a display (Linux servers) it is skipped.
- wry and tao are now direct dependencies and must keep the versions that Tauri uses.
