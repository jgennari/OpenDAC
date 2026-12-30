import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { analyze } from './qualify-usb-dac.mjs';

const exec = promisify(execFile);
const script = fileURLToPath(new URL('./qualify-usb-dac.mjs', import.meta.url));
const scratch = fileURLToPath(new URL('../target/', import.meta.url));

function fixture(requestedSeconds = 1800) {
  const baselineMs = 100;
  const absentMs = 600;
  const signalMs = absentMs + requestedSeconds * 1000 + 10_000;
  const observations = [];
  for (let ms = absentMs; ms <= signalMs + 500; ms += 500) {
    observations.push({ ms, present: false });
  }
  const returnedMs = signalMs + 1000;
  observations.push({ ms: returnedMs, present: true });
  const finalMs = returnedMs + 100;
  const prefill = 96;
  return {
    version: 1, suite: 'usb-dac', device: 'nano', requestedSeconds, firmwareLabel: 'Candidate A',
    host: { hostname: 'bench', platform: 'darwin', release: 'fixture', arch: 'arm64' },
    capturedAt: '2026-12-30T00:00:00Z', acquisitionError: null,
    baseline: { ms: baselineMs, snapshot: { tag: 'DAC1', uptimeMs: 10_000, counters: Array(14).fill(0) } },
    observations, signalMs,
    final: {
      ms: finalMs,
      snapshot: {
        tag: 'DAC1', uptimeMs: 10_000 + finalMs - baselineMs,
        counters: [1, requestedSeconds * 1000 + 4, requestedSeconds * 48_000 + 192,
          0, 0, 32, 192, 10, 2, 0, requestedSeconds * 48_000 + prefill, prefill, 1, 0],
      },
    },
  };
}

function changed(check, mutate, expected = 'incomplete') {
  const evidence = fixture();
  mutate(evidence);
  const result = analyze(evidence);
  assert.equal(result.outcome, expected, check);
  assert.ok(result.reasons.length, check);
  return result;
}

test('a complete run reports nominal steady duration, startup, pacing, and queue metrics', () => {
  const { outcome, metrics } = analyze(fixture());
  assert.equal(outcome, 'pass');
  assert.equal(metrics.steadySeconds, 1800);
  assert.equal(metrics.prefillSeconds, 0.002);
  assert.equal(metrics.netInsertedFrames, 8);
  assert.equal(metrics.minQueueFrames, 32);
  assert.equal(metrics.maxQueueFrames, 192);
  assert.equal(metrics.packetRateHz, 1800004 / 1800.002);
  assert.equal(metrics.stop, 'exit');
});

test('clean exercises below the steady target remain incomplete', () => {
  assert.equal(analyze(fixture(60)).outcome, 'incomplete');
  changed('prefill must be subtracted', (e) => { e.final.snapshot.counters[10]--; });
  const longer = fixture(1801);
  longer.final.snapshot.counters[10] -= 48_000;
  assert.equal(analyze(longer).outcome, 'incomplete');
});

test('rejects retained, missing, mistimed, and reset evidence', () => {
  changed('retained DAC1', (e) => { e.baseline.snapshot.counters = e.final.snapshot.counters; });
  changed('empty DAC1', (e) => { e.final.snapshot.counters.fill(0); });
  changed('reboot', (e) => { e.final.snapshot.uptimeMs = 100; });
  changed('uptime higher but inconsistent', (e) => { e.final.snapshot.uptimeMs = 10_100; });
  changed('no disconnect', (e) => { e.observations.forEach((p) => { p.present = true; }); });
  changed('early return', (e) => { e.observations[5].present = true; });
  changed('no return', (e) => { e.observations.at(-1).present = false; });
  changed('polling gap', (e) => { e.observations.splice(4, 10); });
  changed('missing prompt', (e) => { e.signalMs = null; });
  changed('capture before return', (e) => { e.final.ms = e.signalMs; });
  changed('acquisition interrupted', (e) => { e.acquisitionError = 'SIGINT'; });
  changed('no baseline', (e) => { e.baseline = null; });
});

test('malformed evidence closes the report without qualification', () => {
  assert.equal(analyze(null).outcome, 'incomplete');
  changed('wrong version', (e) => { e.version++; });
  changed('wrong tag', (e) => { e.final.snapshot.tag = 'DAC2'; });
  changed('short payload', (e) => { e.final.snapshot.counters.pop(); });
  for (const value of [-1, 0x1_0000_0000, '1', 0.5, null]) {
    changed(`invalid u32 ${value}`, (e) => { e.final.snapshot.counters[0] = value; });
  }
  changed('impossible prefill', (e) => { e.final.snapshot.counters[11] = 0xffffffff; });
  changed('impossible drift', (e) => { e.final.snapshot.counters[7] = 0xffffffff; });
  changed('unknown stop reason', (e) => { e.final.snapshot.counters[12] = 6; });
  changed('impossible packet size', (e) => { e.final.snapshot.counters[2] = 0xffffffff; });
  changed('unobserved duration', (e) => { e.final.snapshot.counters[10] *= 2; });
});

test('faults and pacing anomalies fail with counters intact', () => {
  for (const [offset, value] of [[0, 2], [3, 1], [4, 1], [6, 257], [9, 1], [12, 3], [13, 90]]) {
    assert.ok(changed(`fault word ${offset}`, (e) => { e.final.snapshot.counters[offset] = value; }, 'fail').metrics);
  }
  changed('slow rate', (e) => { e.final.snapshot.counters.splice(1, 2, 900_000, 43_200_000); }, 'fail');
});

test('CLI replays original evidence and writes private reports, including malformed input', async (t) => {
  await mkdir(scratch, { recursive: true });
  const directory = await mkdtemp(join(scratch, 'usb-dac-test-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const source = join(directory, 'original.json');
  const evidence = fixture();
  await writeFile(source, JSON.stringify({ outcome: 'fail', evidence }));
  const out = join(directory, 'replayed');
  await exec(process.execPath, [script, '--replay', source, '--out', out]);
  const report = JSON.parse(await readFile(join(out, 'report.json'), 'utf8'));
  assert.equal(report.mode, 'replay');
  assert.equal(report.outcome, 'pass');
  assert.deepEqual(report.evidence, evidence);
  assert.match(await readFile(join(out, 'report.md'), 'utf8'), /Outcome \*\*pass\*\*/);
  if (process.platform !== 'win32') {
    for (const path of [out, join(out, 'report.json'), join(out, 'report.md')]) {
      assert.equal((await stat(path)).mode & 0o077, 0);
    }
  }
  await writeFile(source, '{');
  const malformed = join(directory, 'malformed');
  await assert.rejects(exec(process.execPath, [script, '--replay', source, '--out', malformed]), { code: 1 });
  assert.match(await readFile(join(malformed, 'report.md'), 'utf8'), /Outcome \*\*incomplete\*\*/);
  await assert.rejects(exec(process.execPath, [script, '--replay', source, '--label', 'Replacement']), { code: 2 });
  await assert.rejects(exec(process.execPath, [script, '--device', 'nano', '--suite', 'usb-dac', '--seconds', '0']), { code: 2 });
});

test('capture verifies a baseline and performs only presence probes before an early return', {
  skip: process.platform === 'win32',
}, async (t) => {
  await mkdir(scratch, { recursive: true });
  const directory = await mkdtemp(join(scratch, 'usb-dac-capture-test-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const debug = join(directory, 'debug');
  const log = join(directory, 'calls');
  await mkdir(debug);
  await writeFile(join(debug, 'opendac-sim'), `#!/bin/sh
printf '%s\\n' "$*" >> "$DAC_TEST_CALL_LOG"
case "$(wc -l < "$DAC_TEST_CALL_LOG" | tr -d ' ')" in
  1) printf '%s\\n' '${JSON.stringify(fixture().baseline.snapshot)}' ;;
  2) printf '%s\\n' '{"present":false}' ;;
  3) printf '%s\\n' '{"present":true}' ;;
  *) exit 2 ;;
esac
`, { mode: 0o700 });
  const out = join(directory, 'report');
  await assert.rejects(exec(process.execPath, [script, '--device', 'nano', '--suite', 'usb-dac',
    '--seconds', '1', '--out', out], {
    env: { ...process.env, CARGO_TARGET_DIR: directory, DAC_TEST_CALL_LOG: log },
  }), (error) => {
    assert.equal(error.code, 1);
    assert.match(error.stderr, /Control verified/);
    assert.match(error.stderr, /Control returned before the stop signal/);
    return true;
  });
  assert.deepEqual((await readFile(log, 'utf8')).trim().split('\n'), [
    '--device-dac', '--device-dac --presence', '--device-dac --presence',
  ]);
  const report = JSON.parse(await readFile(join(out, 'report.json'), 'utf8'));
  assert.equal(report.outcome, 'incomplete');
  assert.equal(report.evidence.final, null);
});
