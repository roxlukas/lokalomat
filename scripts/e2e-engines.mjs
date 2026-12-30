#!/usr/bin/env node
// Engine integration tests on small models (M6, ADR 0031).
//
//   node scripts/e2e-engines.mjs <work dir>
//
// Runs the acceptance examples on a clean folder with the smallest chat and decision
// models, on real engines: llama.cpp is installed by the app's own code, the models are
// downloaded and checked with sha256 (about 2.5 GB in total, reused on the next run).
//   1. m5b_acceptance: chat + decision side by side and a gated pipeline.
//   2. m5c_server: the OpenAI-compatible server, key check, streaming, tool call.
// Each example exits with a non-zero code on failure. Environment: SEED_MODELS (folders
// with models laid out as <model>/<variant>/<file>), ENGINES, BUDGET_MB.
import { spawnSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';

const work = process.argv[2] && resolve(process.argv[2]);
if (!work) {
  console.error('usage: node scripts/e2e-engines.mjs <work dir>');
  process.exit(2);
}
const env = { ...process.env, CHAT: 'lfm3-1.7b/q4_k_m', DECISION: 'basal-2.0-mini/q8_0' };
const runs = [
  ['lokalsi-engines', 'm5b_acceptance', 'm5b'],
  ['lokalsi-api-gateway', 'm5c_server', 'm5c'],
];
let failed = 0;
for (const [pkg, example, dir] of runs) {
  const path = resolve(work, dir);
  mkdirSync(path, { recursive: true });
  console.log(`\n=== ${example} (${path})`);
  const r = spawnSync('cargo', ['run', '--release', '-p', pkg, '--example', example, '--', path], {
    stdio: 'inherit',
    env,
  });
  if (r.status !== 0) {
    console.error(`e2e: ${example} FAILED (exit ${r.status})`);
    failed++;
  }
}
console.log(failed ? `\ne2e: ${failed} failed` : '\ne2e: engine integration tests PASSED');
process.exit(failed ? 1 : 0);
