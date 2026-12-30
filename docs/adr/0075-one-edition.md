# ADR 0075: One free edition, and the bridge from Pro

- Status: accepted
- Date: 2026-12-30
- Supersedes: ADR 0035 (free and Pro editions)

## Context

Lubito had a free MIT edition and a paid, closed one with the media modes, MCP, agents and
automations. Free tools of the same scope exist now, and the paid edition had testers but no
paying customers. The product owner decided to publish everything under MIT, in this repository.

## Decision

1. **One repository, one build.** The code of the paid edition moved here: `crates/agents`,
   `automations`, `engines-media`, `api-gateway-media`, `mcp`, `mcp-bridge`, `sonda`,
   `workers/`, `e2e/` and `apps/desktop/src-tauri/src/studio`. The licence check, the licence
   server client, the Pro banner and `lokalsi_core::edition` are gone.
2. **The extension seam stays**, as internal modularity: `Extension` (desktop),
   `GatewayExtension` and `ServerExtension` (gateway). The UI registers its parts in
   `ui/src/features.ts`.
3. **The app keeps the identity of the free edition**: product name "Lubito AI Studio",
   identifier `pl.lokalsi.studio`, its updater key and the GitHub feed. Both editions already
   shared the data folder, so chats, models and settings are there after the switch.
4. **The bridge is the first merged release itself (0.4.0).** The installers are signed twice:
   with the free updater key for `latest.json` on GitHub, and with the key of the paid edition
   for its old feed (`node scripts/release.mjs pro-feed`). A Pro user clicks "Update" as usual.
   - NSIS: `windows/hooks.nsh` removes "Lubito AI Studio Pro" and "Lokalomat Pro" with their own
     uninstallers and keeps a copy of `lokalomat-mcp.exe` at the old path, because Claude Code
     and other programs start the bridge by its full path.
   - MSI: `windows/lubito-upgrade.wxs` lists the upgrade code of the paid edition, so Windows
     Installer removes it. `latest.json` now has `windows-x86_64-msi`, so an app installed from
     the MSI updates with the MSI and no second copy appears. It leaves the same copy of the
     bridge at the old path (`Program Files\Lubito AI Studio Pro`).
   - `.deb`: `conflicts`/`replaces` name the packages of the paid edition. As before, `.deb`
     does not update itself.
   - AppImage: the updater replaces the file in place; the file keeps its old name.
5. **The old Pro feed must stay online**, with the bridge or a newer release in it: a Pro that
   was not started for a year still has to find its way here.
6. **Phones.** `/v1/info` still sends `pro` (always `true` with the media modes) for phones with
   an older app. The launcher icon is no longer switched: both entries in the manifest have the
   same gold icon, so the shortcut a phone already has keeps working.
   **The gold mark of the old Pro is now the mark of Lubito**, on the computer and the phone
   (owner, 2026-12-30); the purple one is gone. The accent colour of the UI stays purple.
7. **Lokalomat Sonda** (ADR 0056) moved too, with neutral texts ("runs here" instead of "buy").
   Releases do not build it until the owner decides about its future.
8. **Third-party licences.** `THIRD-PARTY.md` lists the engines and models the app downloads;
   `scripts/third-party.mjs` collects the licence texts of the bundled libraries for the installers.

## Consequences

- The version jumps to 0.4.0: it must be higher than the last version of both editions (0.3.7).
- A release needs both updater keys once more for every version put into the old Pro feed.
- The git history of the paid edition is not published.
