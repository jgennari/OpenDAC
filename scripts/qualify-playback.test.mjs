import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, stat } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { analyze, metricLines, parseArgs } from './qualify-playback.mjs';

const args = ['--device', 'desktop', '--suite', 'playback'];
const measurements = {
  seconds: 10, rate_hz: 48_000, onset_ms: 225, onset_frame: 10_800,
  audible_frames: 479_999, frame_drift: -1, wall_drift_ms: -0.5,
  underruns: 0, total_underruns: 0, queue_min_frames: 9000,
  queue_peak_frames: 10_900, total_queue_peak_frames: 11_000, left_hz: 997, right_hz: 1499,
  restart_ms: 210, wheel_ms: 600, select_pause_ms: 280, select_resume_ms: 280,
  play_pause_ms: 230, play_resume_ms: 280, back_ms: 610, focus_mute_ms: 10,
};
const controls = new Set([
  'total_underruns', 'total_queue_peak_frames', 'restart_ms', 'wheel_ms', 'select_pause_ms',
  'select_resume_ms', 'play_pause_ms', 'play_resume_ms', 'back_ms', 'focus_mute_ms',
]);

function record(fields = measurements) {
  return ['OPENDAC_PLAYBACK_V1', 'OPENDAC_PLAYBACK_CONTROLS_V1'].map((marker, index) =>
    [marker, ...Object.entries(fields)
      .filter(([key]) => controls.has(key) === Boolean(index))
      .map(([key, value]) => `${key}=${value}`)].join(' ')).join('\n');
}


test('requires the complete desktop playback invocation and validates optional arguments', () => {
  assert.deepEqual(parseArgs(args), { seconds: 30, out: undefined, label: null });
  assert.deepEqual(parseArgs([...args, '--seconds', '120', '--out', 'a b', '--label', 'daily run']),
    { seconds: 120, out: 'a b', label: 'daily run' });
  for (const invalid of [
    [], args.slice(0, 2), ['--device', 'nano', '--suite', 'playback'],
    [...args, '--device', 'desktop'], [...args, '--unknown', 'value'],
    [...args, '--out'], ...['0', '4', '121', '1.5', '-1', 'Infinity', '1e1'].map((value) =>
      [...args, '--seconds', value]),
  ]) assert.throws(() => parseArgs(invalid));
});

test('accepts complete measurement records and checks the requested duration', () => {
  const result = analyze(`running 1 test\n${record()}\ntest result: ok\n`.replaceAll('\n', '\r\n'), 10);
  assert.equal(result.pass, true);
  assert.deepEqual(result.errors, []);
  const lines = metricLines(result);
  assert.equal(lines.length, Object.keys(measurements).length);
  assert.ok(lines.includes('onset_ms=225 (pass)'));
  assert.ok(lines.includes('wall_drift_ms=-0.5 (pass)'));
  assert.ok(lines.every((line) => /^[a-z_]+=-?\d+(?:\.\d+)? \(pass\)$/.test(line)));
  assert.equal(analyze(record(), 11).pass, false);
});

test('fails closed on missing, duplicate, unexpected or malformed measurements', () => {
  const { onset_ms, ...partial } = measurements;
  assert.equal(analyze(record(partial), 10).metrics.onset_ms.status, 'unavailable');
  const playbackOnly = analyze(record().split('\n')[0], 10);
  assert.equal(playbackOnly.metrics.onset_ms.value, 225);
  assert.equal(playbackOnly.metrics.restart_ms.status, 'unavailable');
  assert.equal(playbackOnly.pass, false);
  assert.deepEqual(playbackOnly.errors, ['expected exactly one OPENDAC_PLAYBACK_CONTROLS_V1 measurement record']);
  for (const log of [
    '', 'test result: ok. 0 passed', `${record()}\n${record()}`, `${record()} seconds=10`,
    record(partial), record({ ...measurements, extra: 1 }), record({ ...measurements, left_hz: 'NaN' }),
    record({ ...measurements, rate_hz: 48_000.5 }), record().replace('_V1', '_V2'),
  ]) assert.equal(analyze(log, 10).pass, false);
});

test('rejects excursions in each measurement family and inconsistent counts', () => {
  for (const [key, value] of Object.entries({
    onset_ms: 500, onset_frame: 24_000, wall_drift_ms: -100.1, frame_drift: 481,
    underruns: 1, total_underruns: 1, queue_min_frames: 479, queue_peak_frames: 7199,
    total_queue_peak_frames: 11_281, right_hz: 1501, wheel_ms: 1201, focus_mute_ms: -1,
  })) {
    const result = analyze(record({ ...measurements, [key]: value }), 10);
    assert.equal(result.pass, false, key);
    assert.equal(result.metrics[key].status, 'fail', key);
  }
  assert.equal(analyze(record({ ...measurements, frame_drift: 0 }), 10).pass, false);
  assert.equal(analyze(record({ ...measurements, queue_min_frames: 11_000 }), 10).pass, false);
});

test('writes private failure reports when NANO_RX is missing and refuses to overwrite them', async (t) => {
  const base = fileURLToPath(new URL('../target/', import.meta.url));
  await mkdir(base, { recursive: true });
  const folder = await mkdtemp(join(base, 'playback-cli-test-'));
  t.after(() => rm(folder, { recursive: true, force: true }));
  const out = join(folder, 'new run');
  const script = fileURLToPath(new URL('./qualify-playback.mjs', import.meta.url));
  const run = () => spawnSync(process.execPath, [script, ...args, '--out', out, '--label', 'dry run'], {
    env: { ...process.env, NANO_RX: '' },
    encoding: 'utf8',
  });
  const result = run();
  assert.equal(result.status, 1);
  assert.ok(!result.stdout.includes(out));
  assert.ok(!result.stderr.includes(out));
  const json = join(out, 'report.json');
  const md = join(out, 'report.md');
  const raw = await readFile(json, 'utf8');
  const report = JSON.parse(raw);
  assert.equal(report.status, 'fail');
  assert.equal(report.label, 'dry run');
  assert.equal(report.measurement, 'simulated-native-callback');
  assert.equal(report.host.platform, process.platform);
  assert.match(report.source.commit, /^[0-9a-f]+$/);
  assert.match(report.executionError, /NANO_RX/);
  assert.equal(report.analysis.metrics.onset_ms.status, 'unavailable');
  assert.match(await readFile(md, 'utf8'), /Overall status \*\*fail\*\*/);
  if (process.platform !== 'win32') {
    assert.equal((await stat(out)).mode & 0o077, 0);
    for (const path of [json, md]) assert.equal((await stat(path)).mode & 0o077, 0);
  }
  assert.equal(run().status, 1);
  assert.equal(await readFile(json, 'utf8'), raw);
});
