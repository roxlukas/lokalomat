# ADR 0060: Product name "Lubito AI Studio"

- Status: accepted
- Date: 2026-12-07
- Supersedes the name chosen in ADR 0019 (the rules about what stays are kept)

## Context

The owner renamed the product again: **Lubito AI Studio**, short **Lubito** in UI
texts. The Pro edition becomes **Lubito AI Studio Pro**, short **Lubito Pro**. The
story of the name is in `README.md`.

Unlike the ADR 0019 rename, the app now has users who update automatically
(GitHub releases, Pro customers, Google Play), so a rename that leaves an old copy
installed next to the new one is not acceptable.

## Decision

Only the visible name changes, as in ADR 0019:

- desktop `productName` and window title, phone `productName`, window title and
  Android `app_name`, `index.html` / `mobile.html` titles, macOS microphone text;
- `app.name`, `app.shortName` and every UI text that named the product, in both
  locales. "Lubito" does not decline in Polish, so sentences that used declined
  forms ("Lokalomatowi") are reworded ("aplikacji Lubito");
- metadata written into files (`software` in voice files), the diagnostics bundle
  README, report subjects, suggested file names (`lubito-diagnostics-….zip`,
  `lubito-<kind>-<id>.<ext>` on the phone), the name of the built-in tools in tool
  cards, log lines, crate descriptions, release file names and titles.

These stay, for the reasons in ADR 0019 and because paired phones, MCP clients and
agent configs depend on them:

- app home `Studio Lokalsi`, identifiers `pl.lokalsi.studio` and
  `pl.aitransformation.lokalomat`, `STUDIO_LOKALSI_*`, `LOKALOMAT_*` variables;
- credential store names (`Studio Lokalsi`, `Studio Lokalsi MCP`, `Lokalomat Mobile`);
- pairing link `lokalomat://pair` and payload id `lokalomat-pair-v1`, TLS
  certificate names (`lokalomat.local`; existing certificates are pinned by
  fingerprint on paired phones), `owned_by: "lokalomat"` in the OpenAI API;
- HTTP User-Agents (`Lokalomat/…`, `Lokalomat-Phone/…`, `StudioLokalsi/…`);
- crate, package, binary and repository names, the update URL, the Pro landing URL
  (it changes with the new landing page, separately).

### Updating an installed copy

- **Windows NSIS** (the installer the updater uses): `productName` sets the install
  folder and the "Apps & features" key, so the new installer would not find the old
  copy. `windows/hooks.nsh` (`NSIS_HOOK_POSTINSTALL`) finds the per-user
  "Lokalomat AI Studio" install, runs its uninstaller silently in place and removes
  what is left. Silent uninstall never deletes app data, and models and settings
  live in `Studio Lokalsi`, which no uninstaller touches. The old uninstaller also
  removes the old Start menu and desktop shortcuts; an update (`/UPDATE`, as the
  updater runs it) makes no new shortcuts, so the hook makes them under the new name
  when the user had them, and drops the dead ones of a copy whose folder is gone.
  The main binary keeps its name
  (`studio-lokalsi.exe`), but its folder changes, so Windows Firewall asks once
  more about the LAN server (the app adds no firewall rules itself). The hook
  skips an old copy in the same folder and cleans up only when the old
  uninstaller succeeds.
- **Windows MSI**: the WiX upgrade code is derived from `productName`; it is pinned to
  the old value (`db97f0b8-…`) so the MSI major upgrade removes the old product;
  the new one goes to a folder with the new name. Tauri's template keeps shortcuts
  during an upgrade (it skips `RemoveShortcuts`), so the old ones would stay and point
  to a deleted program, and it makes the desktop shortcut only if one with the new
  name exists. `windows/lubito-upgrade.wxs` removes the old shortcuts and makes the
  desktop shortcut when the user had the old one.
- **Linux deb**: the package name follows `productName` (`lubito-ai-studio`); it
  declares `Conflicts`/`Replaces: lokalomat-ai-studio`. The AppImage is a single file
  and needs nothing.
- **Android**: the package name stays, so Play updates in place; the store listing
  name is changed by the owner in Play Console.
- **Pro** does the same in its own repository: its hook removes "Lokalomat Pro".

### Pro

Pro (`roxlukas/lokalomat-pro`) follows the same rules: product "Lubito AI Studio Pro",
its own hook removes "Lokalomat Pro", MSI upgrade code pinned, deb replaces
`lokalomat-pro`. The licence texts call it "Lubito Pro (Lubito AI Studio Pro, formerly
Lokalomat Pro)" so keys bought before the rename are clearly covered. The model the
app adds to Droid's settings is now named "Lubito"; an entry still named "Lokalomat"
is replaced, so the user does not get two (`custom:Lubito-N` is computed on every
start, nothing stores the old one). Internal ids such as the OpenCode provider key
`lokalomat` stay. Sonda keeps its name until the owner chooses a new one; its
texts already name Lubito Pro.

## Consequences

- The first release under the new name is **0.3.0** (free and Pro), so the rename is
  visible as a new line of versions.
- The first Lubito release must be tested as an update from the last Lokalomat
  release on Windows (updater and manual setup) and on Ubuntu (deb), not only as a
  clean install.
- The logo, the Sonda name and the landing page are separate changes.
