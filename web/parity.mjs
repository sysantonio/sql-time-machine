import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import assert from 'node:assert/strict';
import { comparePlans } from './compare.mjs';

const bytes = readFileSync('target/wasm32-unknown-unknown/release/sql_time_machine.wasm');
const request = {
  before: [readFileSync('examples/before.json', 'utf8')],
  after: [readFileSync('examples/after.json', 'utf8')],
  max_percent: 20, min_ms: 5, minimum: 1, scan: true, reads: 100, writes: 1,
};
const result = await comparePlans(bytes, request);
const cli = spawnSync('target/release/sql-time-machine', [
  '--before', 'examples/before.json', '--after', 'examples/after.json',
  '--fail-on-scan', '--max-read-blocks-increase', '100', '--max-temp-blocks-increase', '1',
  '--json', '--redact',
], {encoding: 'utf8'});
assert.equal(cli.status, 1, cli.stderr);
assert.deepEqual(result, JSON.parse(cli.stdout));
assert.equal(result.failed, true);
assert.equal(result.redacted, true);
assert.ok(!JSON.stringify(result).includes('orders'));
await assert.rejects(comparePlans(bytes, {...request, before: ['{']}), /sample 1/);
assert.equal((await comparePlans(bytes, {...request, after: request.before})).failed, false);
console.log('Rust and WebAssembly agree on every field. Invalid input rejected.');
