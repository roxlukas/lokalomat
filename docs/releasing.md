# Releasing Lubito AI Studio

How a release is prepared, built, signed and published. Background and decisions: ADR 0029
(release builds and signed updates), ADR 0066 (Linux arm64), ADR 0075 (one edition). GitHub
Actions checks pull requests but does not build releases. They are built by hand: Windows on the
owner's PC, Linux x64 in an Ubuntu 24.04 container, Linux arm64 on a machine with Ubuntu 24.04.

## What a release contains

| File | Platform |
|---|---|
| `Lubito-AI-Studio_<version>_x64-setup.exe` | Windows, per-user NSIS installer (an app installed from it updates with it) |
| `Lubito-AI-Studio_<version>_x64_pl-PL.msi` | Windows, for admins (an app installed from it updates with it) |
| `Lubito-AI-Studio_<version>_amd64.AppImage`, `…_aarch64.AppImage` | Linux x64 and arm64 (the only Linux format that updates itself) |
| `Lubito-AI-Studio_<version>_amd64.deb`, `…_arm64.deb` | Linux x64 and arm64 |
| `latest.json`, `SHA256SUMS.txt` | written by `publish` |

macOS is not released. The installers are not signed with a publisher certificate, so the
release notes say that Windows SmartScreen may warn.

## 1. Prepare

1. **Version.** Raise it in `Cargo.toml` (`[workspace.package]`), `package.json`,
   `apps/desktop/package.json`, `apps/mobile/package.json`, `ui/package.json`,
   `e2e/package.json`, `apps/sonda/package.json`, `apps/sonda/ui/package.json`,
   `apps/desktop/src-tauri/tauri.conf.json`, `apps/sonda/src-tauri/tauri.conf.json` and
   `apps/mobile/src-tauri/tauri.conf.json` (there also `bundle.android.versionCode`, which
   Google Play accepts only once). Then refresh the lock files:

   ```sh
   cargo update --workspace --offline
   npm install --package-lock-only --offline --ignore-scripts
   ```

   `node scripts/release.mjs build` stops when `Cargo.toml`, `package.json` and
   `tauri.conf.json` disagree. Run `npm ci` and wait for it to finish before the first commit:
   the gate needs `node_modules`.
2. **Updater key.** `plugins.updater.pubkey` in `apps/desktop/src-tauri/tauri.conf.json` must be
   the public key of the private key you sign with. Compare the key ids; a wrong key makes every
   installed app refuse the update:

   ```sh
   node -e "const c=require('./apps/desktop/src-tauri/tauri.conf.json');console.log(Buffer.from(c.plugins.updater.pubkey,'base64').toString().split('\n')[0])"
   node -e "console.log(Buffer.from(require('fs').readFileSync(process.argv[1],'utf8').trim(),'base64').toString().split('\n')[0])" <key>.pub
   ```

   The private key and its password stay outside every repository and are never printed.
3. **Pull request.** Put the bump on a branch `release/<version>`, pass the gate
   (`sh scripts/quality-gate.sh pr`) and build from that commit. Merge the pull request before
   the release is published: the tag is created on `main` when the draft is published.
4. **Release notes** (`notes.md`, Polish). The first paragraph is shown in the app's update
   banner, so make it one short sentence in plain words. Then bullets for the changes, then the
   remark about unsigned installers and the SHA-256 sums.

## 2. Build

Both builds need `TAURI_SIGNING_PRIVATE_KEY` (the key file's path) and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Each writes `target/release-out/<version>/` with the
installers, and `platforms-<os>.json` with their updater signatures.

**Windows** (do not set `CARGO_TARGET_DIR`: the script reads `target/release/bundle`):

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = '<path of the key>'
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = (Get-Content '<path of the password file>' -Raw).Trim()
node scripts/release.mjs build
```

**Linux x64.** Build on Ubuntu 24.04, best in an `ubuntu:24.04` container: an AppImage carries the
libraries of the system it was built on, so one built on a newer Ubuntu does not start on 24.04.
In a container set `APPIMAGE_EXTRACT_AND_RUN=1` (there is no FUSE). Use a clean clone:

```sh
git clone --branch release/<version> https://github.com/roxlukas/lokalomat.git lokalomat
cd lokalomat && npm ci
# Keep the key and password on a tmpfs, owner-only (chmod 600), and remove them afterwards.
export TAURI_SIGNING_PRIVATE_KEY=/dev/shm/relkeys/lubito.key
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(cat /dev/shm/relkeys/lubito.pass)"
node scripts/release.mjs build
rm -rf /dev/shm/relkeys
```

Run the build detached (`setsid nohup … &`) with a log, since it takes about ten minutes, and
copy `target/release-out/<version>/` back to the Windows PC with `scp -r`.

**Linux arm64.** The same on an arm64 machine with Ubuntu 24.04. On a rented machine build without
the key, so it never leaves the owner's PC: `LUBITO_RELEASE_UNSIGNED=1 node scripts/release.mjs build`.
Copy the folder back and sign it in the checkout of the same version, with the two key variables set:

```sh
node scripts/release.mjs sign <linux arm64 folder>
```

Start every AppImage once on a clean Ubuntu 24.04 before publishing.

**Check the signatures** before publishing. The key id of each signature must be the one in
`tauri.conf.json`:

```sh
node -e "const p=require(process.argv[1]);for(const [k,v] of Object.entries(p)){const l=Buffer.from(v.signature,'base64').toString().split('\n');console.log(k, Buffer.from(l[1],'base64').subarray(2,10).reverse().toString('hex').toUpperCase())}" target/release-out/<version>/platforms-win32.json
```

## 3. Publish

```sh
node scripts/release.mjs publish notes.md <windows folder> <linux folder> <linux arm64 folder>
```

This merges the folders, writes `latest.json` and `SHA256SUMS.txt` and creates a **draft**
release `v<version>` in `roxlukas/lokalomat`. Nothing reaches users until the owner publishes
the draft on GitHub: the updater reads `releases/latest`, which skips drafts.

## 4. The old Pro feed (ADR 0075)

Users of the former paid edition get this app through their old update feed. The feed offers
0.4.0; from there the app updates from GitHub like every other. So a new release does not need this
step, but the feed must stay online and the GitHub release `v0.4.0`, which holds its files, must
not be deleted.

To move the feed to a newer version, after the GitHub release is public set the variables of step 2
to the key of the **paid** edition and run:

```sh
node scripts/release.mjs pro-feed notes.md <windows folder> <linux folder> <linux arm64 folder>
```

Check that the key id of its signatures is the one built into the paid edition, then upload
`target/release-out/<version>-pro-feed/latest.json` in place of the old feed's file.

## 5. After publishing

- Install the previous version, open Settings → About, press "Check now" and update.
- Keep the build folders until the update path is confirmed.

## Pitfalls seen

- The updater key in `main` once differed from the key that signed the installers (compare the
  key ids as in step 1.2).
- `npm ci` still running when the first commit starts makes the gate fail on a missing
  `svelte-check`.
- The Windows build writes into `target/release`; never share that `target` folder with another
  build of the same version (the script takes the installer by version).
