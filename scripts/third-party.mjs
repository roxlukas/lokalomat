// Collects the licence texts of the Rust crates and npm packages inside the
// installers (ADR 0075): node scripts/third-party.mjs <output file>
// Rust: normal and build dependencies of the desktop app and the MCP bridge.
// npm: what the UI bundles (production dependencies of @lokalsi/ui).
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const LICENCE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense|ofl)([-_.].*)?$/i;

/** Texts of the licence files in a package folder. */
function textsIn(dir) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isFile() && LICENCE_FILE.test(e.name))
    .map((e) => readFileSync(join(dir, e.name), 'utf8').replaceAll('\r\n', '\n').trim())
    .filter(Boolean);
}

function rustPackages() {
  const meta = JSON.parse(
    execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'], { cwd: ROOT, maxBuffer: 1 << 28, encoding: 'utf8' }),
  );
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const members = new Set(meta.workspace_members);
  const seen = new Set();
  const queue = meta.packages.filter((p) => ['studio-lokalsi', 'lokalsi-mcp-bridge'].includes(p.name) && members.has(p.id)).map((p) => p.id);
  if (queue.length !== 2) throw new Error('the app or the MCP bridge is missing from the workspace');
  while (queue.length) {
    const id = queue.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const d of nodes.get(id)?.deps ?? []) if (d.dep_kinds.some((k) => k.kind !== 'dev')) queue.push(d.pkg);
  }
  return meta.packages
    .filter((p) => seen.has(p.id) && !members.has(p.id))
    .map((p) => ({ name: p.name, version: p.version, license: p.license ?? `see ${p.license_file}`, url: p.repository ?? '', texts: textsIn(dirname(p.manifest_path)) }));
}

function npmPackages() {
  const seen = new Map();
  const visit = (name, from) => {
    // Node's own lookup: the nearest node_modules up from the package that asks.
    for (let dir = from; ; dir = dirname(dir)) {
      const candidate = join(dir, 'node_modules', name);
      if (existsSync(join(candidate, 'package.json'))) {
        if (seen.has(candidate)) return;
        const pkg = JSON.parse(readFileSync(join(candidate, 'package.json'), 'utf8'));
        const repo = typeof pkg.repository === 'string' ? pkg.repository : (pkg.repository?.url ?? '');
        seen.set(candidate, { name: pkg.name, version: pkg.version, license: pkg.license ?? 'unknown', url: repo, texts: textsIn(candidate) });
        for (const dep of Object.keys(pkg.dependencies ?? {})) visit(dep, candidate);
        return;
      }
      if (dir === ROOT || dirname(dir) === dir) return;
    }
  };
  const ui = JSON.parse(readFileSync(join(ROOT, 'ui', 'package.json'), 'utf8'));
  for (const dep of Object.keys(ui.dependencies ?? {})) visit(dep, join(ROOT, 'ui'));
  // Svelte is a build dependency, but its runtime is in the bundle.
  visit('svelte', join(ROOT, 'ui'));
  return [...seen.values()];
}

const out = process.argv[2];
if (!out) {
  console.error('usage: node scripts/third-party.mjs <output file>');
  process.exit(1);
}
const packages = [...rustPackages(), ...npmPackages()].sort((a, b) => a.name.localeCompare(b.name));
const unknown = packages.filter((p) => !p.license || p.license === 'unknown');
if (unknown.length) {
  console.error(`no licence stated: ${unknown.map((p) => p.name).join(', ')}`);
  process.exit(1);
}
// The same text (Apache-2.0 above all) is printed once, with every package that uses it.
const byText = new Map();
for (const p of packages) for (const text of p.texts) byText.set(text, [...(byText.get(text) ?? []), `${p.name} ${p.version}`]);
const lines = ['Third-party software in Lubito AI Studio', '', ...packages.map((p) => `${p.name} ${p.version} | ${p.license} | ${p.url}`)];
for (const [text, users] of byText) lines.push('', '='.repeat(78), users.join(', '), '-'.repeat(78), text);
mkdirSync(dirname(resolve(out)), { recursive: true });
writeFileSync(out, lines.join('\n') + '\n');
console.log(`third-party: ${packages.length} packages, ${byText.size} licence texts -> ${out}`);
