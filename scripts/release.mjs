#!/usr/bin/env node
// Release builds with signed updates (M6, ADR 0029).
//
//   node scripts/release.mjs build
//       On each platform (Windows on the main test PC, Linux x64 and arm64): builds the
//       installers with updater signatures and collects them in
//       target/release-out/<version>/ under names without spaces.
//       Needs TAURI_SIGNING_PRIVATE_KEY (the key file's path or its content)
//       and TAURI_SIGNING_PRIVATE_KEY_PASSWORD. The key never enters the repo.
//       With LUBITO_RELEASE_UNSIGNED=1 it builds without the key and leaves the
//       updater signatures empty (Linux arm64 on a throwaway OCI machine, ADR 0068);
//       `sign` fills them in on the machine that has the key.
//
//   node scripts/release.mjs sign <dir>
//       Signs the updater files of an unsigned build folder with
//       TAURI_SIGNING_PRIVATE_KEY(_PASSWORD) and writes the signatures into its
//       platforms-*.json (ADR 0068).
//
//   node scripts/release.mjs pro-feed <notes.md> [dir ...]
//       With the updater key of the old paid edition: writes the latest.json that
//       moves its users to this app (ADR 0075).
//
//   node scripts/release.mjs publish <notes.md> [dir ...]
//       Merges the collected folders (default: this machine's), writes
//       latest.json and SHA256SUMS.txt and creates a DRAFT GitHub release
//       v<version>. Updates reach users only when the owner publishes it:
//       the updater reads releases/latest, which skips drafts.
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CONF = JSON.parse(readFileSync(join(ROOT, 'apps/desktop/src-tauri/tauri.conf.json'), 'utf8'));
const VERSION = CONF.version;
const REPO = 'roxlukas/lokalomat';
const NAME = 'Lubito-AI-Studio';
const OUT = join(ROOT, 'target', 'release-out', VERSION);
const BUNDLE = join(ROOT, 'target', 'release', 'bundle');

function die(msg) {
  console.error(`release: ${msg}`);
  process.exit(1);
}

function sha256(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

/** Installer files per platform: [bundle folder, file filter, updater platform key or null]. */
function targets() {
  if (process.platform === 'win32') {
    return [
      ['nsis', (f) => f.endsWith('-setup.exe'), 'windows-x86_64'],
      // An app installed from the MSI updates with the MSI (the updater asks for this key first).
      ['msi', (f) => f.endsWith('.msi'), 'windows-x86_64-msi'],
    ];
  }
  if (process.platform === 'linux') {
    return [
      // The updater's key follows the CPU: x86_64 or aarch64 (ADR 0066).
      ['appimage', (f) => f.endsWith('.AppImage'), process.arch === 'arm64' ? 'linux-aarch64' : 'linux-x86_64'],
      ['deb', (f) => f.endsWith('.deb'), null],
    ];
  }
  die('only Windows and Linux are released (ADR 0029)');
}

/** The app shows the Cargo version and the updater compares the Tauri one: they must match. */
function checkVersions() {
  const cargo = readFileSync(join(ROOT, 'Cargo.toml'), 'utf8').match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  const npm = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8')).version;
  if (cargo !== VERSION || npm !== VERSION) {
    die(`versions differ: tauri.conf.json ${VERSION}, Cargo.toml ${cargo}, package.json ${npm}`);
  }
}

function build() {
  checkVersions();
  const unsigned = process.env.LUBITO_RELEASE_UNSIGNED === '1';
  if (!unsigned && !process.env.TAURI_SIGNING_PRIVATE_KEY) {
    die('set TAURI_SIGNING_PRIVATE_KEY (path or content of the updater key)');
  }
  if (CONF.plugins?.updater?.pubkey?.includes('PENDING')) die('the updater public key is not in tauri.conf.json yet');
  // A file, not inline JSON: cmd.exe (npm.cmd) strips the quotes of an inline value.
  mkdirSync(join(ROOT, 'target'), { recursive: true });
  // The stdio bridge for MCP clients ships next to the app (ADR 0034); the app finds it in its resources.
  const bridgeName = process.platform === 'win32' ? 'lokalomat-mcp.exe' : 'lokalomat-mcp';
  execFileSync('cargo', ['build', '--release', '-p', 'lokalsi-mcp-bridge'], { cwd: ROOT, stdio: 'inherit' });
  const bridge = join(ROOT, 'target', 'release', bridgeName);
  if (!existsSync(bridge)) die(`the MCP bridge was not built: ${bridge}`);
  // The licence texts of the bundled libraries (ADR 0075).
  const notices = join(ROOT, 'target', 'THIRD-PARTY-LICENSES.txt');
  execFileSync(process.execPath, [join(ROOT, 'scripts', 'third-party.mjs'), notices], { cwd: ROOT, stdio: 'inherit' });
  const tauriConfig = join(ROOT, 'target', 'release-config.json');
  writeFileSync(tauriConfig, JSON.stringify({ bundle: { createUpdaterArtifacts: !unsigned, resources: { [bridge]: bridgeName, [notices]: 'THIRD-PARTY-LICENSES.txt' } } }));
  const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
  execFileSync(npm, ['run', 'tauri', 'build', '--', '--config', tauriConfig], {
    cwd: ROOT,
    stdio: 'inherit',
    shell: process.platform === 'win32',
  });
  mkdirSync(OUT, { recursive: true });
  const manifest = {};
  for (const [folder, match, platform] of targets()) {
    const dir = join(BUNDLE, folder);
    const file = readdirSync(dir).find((f) => match(f) && f.includes(VERSION));
    if (!file) die(`no ${folder} installer for ${VERSION} in ${dir}`);
    // GitHub turns spaces in asset names into dots; use names without spaces.
    const name = `${NAME}_${file.slice(file.indexOf(VERSION))}`;
    copyFileSync(join(dir, file), join(OUT, name));
    if (platform && unsigned) {
      manifest[platform] = { file: name, signature: null };
    } else if (platform) {
      const sig = join(dir, `${file}.sig`);
      if (!existsSync(sig)) die(`missing updater signature ${sig}`);
      manifest[platform] = { file: name, signature: readFileSync(sig, 'utf8').trim() };
    }
    console.log(`  ${name}  ${sha256(join(OUT, name))}`);
  }
  const arch = process.platform === 'linux' && process.arch === 'arm64' ? '-arm64' : '';
  writeFileSync(join(OUT, `platforms-${process.platform}${arch}.json`), JSON.stringify(manifest, null, 2));
  console.log(`release: collected in ${OUT}`);
}

/**
 * Signs one installer with TAURI_SIGNING_PRIVATE_KEY(_PASSWORD) and returns the signature.
 * It is bound to this checkout's version: run it in the release checkout of that version.
 */
function signFile(dir, name) {
  if (!process.env.TAURI_SIGNING_PRIVATE_KEY) die('set TAURI_SIGNING_PRIVATE_KEY (path or content of the updater key)');
  const file = join(dir, name);
  if (!existsSync(file)) die(`missing ${file}`);
  if (!name.includes(`_${VERSION}_`)) die(`${name} is not version ${VERSION}: run this in the release/<v> checkout`);
  // `tauri signer sign` reads a key file only from _PATH; the build accepts either in TAURI_SIGNING_PRIVATE_KEY.
  const env = { ...process.env };
  if (existsSync(env.TAURI_SIGNING_PRIVATE_KEY)) {
    env.TAURI_SIGNING_PRIVATE_KEY_PATH = env.TAURI_SIGNING_PRIVATE_KEY;
    delete env.TAURI_SIGNING_PRIVATE_KEY;
  }
  // The key and its password come from the environment, never from the command line.
  // Bound to the version like the build's own signatures (trusted comment `version:`).
  execFileSync(process.platform === 'win32' ? 'npx.cmd' : 'npx', ['tauri', 'signer', 'sign', '--app-version', VERSION, file], {
    cwd: ROOT,
    env,
    stdio: 'inherit',
    shell: process.platform === 'win32',
  });
  const signature = readFileSync(`${file}.sig`, 'utf8').trim();
  // The manifest carries the signature; a leftover .sig would be published as an installer.
  rmSync(`${file}.sig`);
  console.log(`  signed ${name}`);
  return signature;
}

/** `platforms-*.json` of a build folder: [path, content] pairs. */
function manifests(dir) {
  return readdirSync(dir)
    .filter((f) => f.startsWith('platforms-'))
    .map((f) => [join(dir, f), JSON.parse(readFileSync(join(dir, f), 'utf8'))]);
}

/** Signs the updater files of an unsigned build folder (ADR 0068); the key stays on this machine. */
function sign(dir) {
  if (!dir || !existsSync(dir)) die('usage: sign <dir>');
  for (const [path, manifest] of manifests(dir)) {
    for (const entry of Object.values(manifest)) entry.signature ||= signFile(dir, entry.file);
    writeFileSync(path, JSON.stringify(manifest, null, 2));
  }
}

/** First paragraph of the notes: the app shows it in the update banner. */
function summaryOf(notes) {
  return notes.split(/\n\s*\n/).find((p) => p.trim() && !p.startsWith('#'))?.trim() ?? '';
}

/**
 * The update feed of the old paid edition (ADR 0075): the same installers, signed
 * with ITS updater key (the only one those apps trust). Upload the file as the
 * old feed's latest.json after the GitHub release is public.
 */
function proFeed(notesPath, dirs) {
  if (!notesPath || !existsSync(notesPath)) die('usage: pro-feed <notes.md> [dir ...]');
  const platforms = {};
  for (const dir of dirs.length ? dirs.map((d) => resolve(d)) : [OUT]) {
    for (const [, manifest] of manifests(dir)) {
      for (const [key, { file }] of Object.entries(manifest)) {
        platforms[key] = { signature: signFile(dir, file), url: `https://github.com/${REPO}/releases/download/v${VERSION}/${file}` };
      }
    }
  }
  if (!Object.keys(platforms).length) die('no updater platforms collected');
  const out = join(ROOT, 'target', 'release-out', `${VERSION}-pro-feed`);
  mkdirSync(out, { recursive: true });
  const latest = { version: VERSION, notes: summaryOf(readFileSync(notesPath, 'utf8')), pub_date: new Date().toISOString(), platforms };
  writeFileSync(join(out, 'latest.json'), JSON.stringify(latest, null, 2) + '\n');
  console.log(`release: ${join(out, 'latest.json')}`);
}

function publish(notesPath, dirs) {
  if (!notesPath || !existsSync(notesPath)) die('usage: publish <notes.md> [dir ...]');
  const notes = readFileSync(notesPath, 'utf8');
  const folders = dirs.length ? dirs.map((d) => resolve(d)) : [OUT];
  const staging = join(ROOT, 'target', 'release-out', `${VERSION}-publish`);
  mkdirSync(staging, { recursive: true });
  const platforms = {};
  const assets = [];
  for (const dir of folders) {
    for (const f of readdirSync(dir)) {
      if (f.startsWith('platforms-')) {
        for (const [key, { file, signature }] of Object.entries(JSON.parse(readFileSync(join(dir, f), 'utf8')))) {
          if (!signature) die(`${f} in ${dir} is not signed yet: run sign <dir> first`);
          platforms[key] = {
            signature,
            url: `https://github.com/${REPO}/releases/download/v${VERSION}/${file}`,
          };
        }
      } else if (f.startsWith(NAME)) {
        copyFileSync(join(dir, f), join(staging, f));
        assets.push(join(staging, f));
      }
    }
  }
  if (!Object.keys(platforms).length) die('no updater platforms collected');
  const summary = summaryOf(notes);
  const latest = { version: VERSION, notes: summary, pub_date: new Date().toISOString(), platforms };
  writeFileSync(join(staging, 'latest.json'), JSON.stringify(latest, null, 2) + '\n');
  const sums = assets.map((a) => `${sha256(a)}  ${basename(a)}`).join('\n') + '\n';
  writeFileSync(join(staging, 'SHA256SUMS.txt'), sums);
  console.log(sums);
  execFileSync(
    'gh',
    [
      'release', 'create', `v${VERSION}`, '--repo', REPO, '--draft',
      '--title', `Lubito AI Studio ${VERSION}`, '--notes-file', notesPath,
      ...assets, join(staging, 'latest.json'), join(staging, 'SHA256SUMS.txt'),
    ],
    { stdio: 'inherit' },
  );
  console.log(`release: draft v${VERSION} created; publish it on GitHub to start updates.`);
}

const [cmd, ...rest] = process.argv.slice(2);
if (cmd === 'build') build();
else if (cmd === 'sign') sign(rest[0]);
else if (cmd === 'pro-feed') proFeed(rest[0], rest.slice(1));
else if (cmd === 'publish') publish(rest[0], rest.slice(1));
else die('usage: node scripts/release.mjs build | sign <dir> | publish <notes.md> [dir ...] | pro-feed <notes.md> [dir ...]');
