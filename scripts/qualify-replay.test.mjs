import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

test('replay linked v0.5.14 replies through the player CLI without PRF1', t => {
  const base = mkdtempSync(join(tmpdir(), 'nano-replay-'));
  t.after(() => rmSync(base, { recursive: true, force: true }));
  const out = join(base, 'run');
  const fixture = fileURLToPath(new URL('./tests/fixtures/virtual-nano-0514.trace', import.meta.url));
  execFileSync(process.execPath, [fileURLToPath(new URL('./qualify.mjs', import.meta.url)),
    '--suite', 'player', '--replay', fixture, '--out', out]);
  const report = JSON.parse(readFileSync(join(out, 'report.json'), 'utf8'));
  assert.equal(report.invocation.mode, 'replay');
  assert.equal(report.status, 'pass');
  assert.equal(report.analysis.metrics, null);
  assert.equal(report.analysis.playback.advancingPairs, 6);
  assert.equal(report.analysis.stacks.pspBytes, 6464);
  assert.deepEqual(readFileSync(join(out, 'trace.raw')), readFileSync(fixture));
  assert.match(readFileSync(join(out, 'report.md'), 'utf8'), /replay/);
});
