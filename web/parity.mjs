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

await assert.rejects(comparePlans(bytes, {...request, unexpected: true}), /unknown request field/);
await assert.rejects(comparePlans(bytes, {...request, minimum: 31}), /invalid sample count/);
const {instance}=await WebAssembly.instantiate(bytes);
const duplicate=new TextEncoder().encode(JSON.stringify(request).replace('"scan":true','"scan":false,"scan":true'));
const pointer=instance.exports.prepare(duplicate.length);
new Uint8Array(instance.exports.memory.buffer,pointer,duplicate.length).set(duplicate);
const address=instance.exports.analyze();
const resultBytes=new Uint8Array(instance.exports.memory.buffer,address,instance.exports.result_size());
assert.equal(JSON.parse(new TextDecoder().decode(resultBytes)).error,'invalid request');
console.log('Strict browser request envelope validated.');
