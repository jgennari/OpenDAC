import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { mkdir, mkdtemp, open, readFile, stat, writeFile } from 'node:fs/promises';
import { cpus, release } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const usage = 'Usage: node scripts/qualify-playback.mjs --device desktop --suite playback [--seconds N] [--out DIR] [--label LABEL]';
const rate = 48_000;
const markers = ['OPENDAC_PLAYBACK_V1', 'OPENDAC_PLAYBACK_CONTROLS_V1'];

export function parseArgs(args) {
  const options = new Map();
  for (let i = 0; i < args.length; i += 2) {
    const [name, value] = args.slice(i, i + 2);
    if (!['--device', '--suite', '--seconds', '--out', '--label'].includes(name)) {
      throw new Error(`unknown option ${name}`);
    }
    if (options.has(name)) throw new Error(`duplicate option ${name}`);
    if (!value || value.startsWith('--')) throw new Error(`expected a value for ${name}`);
    options.set(name, value);
  }
  if (options.get('--device') !== 'desktop' || options.get('--suite') !== 'playback') {
    throw new Error('expected --device desktop --suite playback');
  }
  const duration = options.get('--seconds') ?? '30';
  const seconds = Number(duration);
  if (!/^\d+$/.test(duration) || seconds < 5 || seconds > 120) {
    throw new Error('--seconds must be an integer from 5 to 120');
  }
  return { seconds, out: options.get('--out'), label: options.get('--label') ?? null };
}

export function analyze(log, seconds) {
  const lines = log.split(/\r?\n/);
  const values = new Map();
  const errors = [];
  for (const marker of markers) {
    const rows = lines.filter((line) => line.startsWith(marker));
    if (rows.length !== 1 || !rows[0].startsWith(`${marker} `)) {
      errors.push(`expected exactly one ${marker} measurement record`);
      continue;
    }
    for (const field of rows[0].slice(marker.length + 1).split(/ +/)) {
      const match = /^([a-z_]+)=(-?\d+(?:\.\d+)?)$/.exec(field);
      if (!match || values.has(match[1])) {
        errors.push('invalid or duplicate measurement field');
        continue;
      }
      values.set(match[1], Number(match[2]));
    }
  }

  const metrics = {};
  function check(name, limit, accepts, integer = false) {
    const value = values.get(name);
    values.delete(name);
    const valid = Number.isFinite(value) && (!integer || Number.isSafeInteger(value));
    metrics[name] = {
      value: valid ? value : null,
      limit,
      status: valid ? (accepts(value) ? 'pass' : 'fail') : 'unavailable',
    };
  }

  const exact = (name, expected) => check(name, `= ${expected}`, (v) => v === expected, true);
  const range = (name, low, high, integer = false) => {
    check(name, `${low} to ${high}`, (v) => v >= low && v <= high, integer);
  };
  exact('seconds', seconds);
  exact('rate_hz', rate);
  check('onset_ms', '0 to <500', (v) => v >= 0 && v < 500);
  range('onset_frame', 0, rate / 2 - 1, true);
  range('audible_frames', seconds * rate - 480, seconds * rate + 480, true);
  range('frame_drift', -480, 480, true);
  range('wall_drift_ms', -100, 100);
  exact('underruns', 0);
  exact('total_underruns', 0);
  range('queue_min_frames', 480, 11_280, true);
  range('queue_peak_frames', 7_200, 11_280, true);
  range('total_queue_peak_frames', 7_200, 11_280, true);
  check('left_hz', '997 ± <2', (v) => Math.abs(v - 997) < 2);
  check('right_hz', '1499 ± <2', (v) => Math.abs(v - 1499) < 2);
  for (const [name, max] of Object.entries({
    restart_ms: 550, wheel_ms: 1200, select_pause_ms: 350, select_resume_ms: 550,
    play_pause_ms: 300, play_resume_ms: 400, back_ms: 1200, focus_mute_ms: 100,
  })) range(name, 0, max);

  const value = (name) => metrics[name].value;
  if (value('audible_frames') !== null && value('frame_drift') !== null &&
      value('audible_frames') - seconds * rate !== value('frame_drift')) {
    errors.push('frame drift disagrees with the audible frame count');
  }
  const queue = ['queue_min_frames', 'queue_peak_frames', 'total_queue_peak_frames']
    .map(value).filter((frames) => frames !== null);
  if (queue.some((frames, index) => index > 0 && frames < queue[index - 1])) {
    errors.push('inconsistent queue bounds');
  }
  if (values.size) errors.push('unexpected measurement fields');
  const pass = errors.length === 0 && Object.values(metrics).every((metric) => metric.status === 'pass');
  return { pass, errors, metrics };
}

export function metricLines(analysis) {
  return Object.entries(analysis.metrics)
    .filter(([, metric]) => metric.value !== null)
    .map(([name, metric]) => `${name}=${metric.value} (${metric.status})`);
}

async function outputDirectory(out) {
  const base = out ? dirname(out) : join(root, 'target', 'qualification');
  await mkdir(base, { recursive: true, mode: 0o700 });
  if (!out) return mkdtemp(join(base, 'desktop-playback-'));
  await mkdir(out, { mode: 0o700 });
  return out;
}

function git(...args) {
  const result = spawnSync('git', args, { cwd: root, encoding: 'utf8', windowsHide: true });
  if (result.status !== 0) throw new Error(`git ${args[0]} failed`);
  return result.stdout.trim();
}

async function imageIdentity(path) {
  const info = await stat(path);
  if (!info.isFile() || !info.size) throw new Error('NANO_RX must be a nonempty linked player image file');
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return { path, bytes: info.size, sha256: hash.digest('hex') };
}

async function runTest(image, seconds, log) {
  const file = await open(log, 'wx', 0o600);
  try {
    const child = spawn('cargo', [
      'test', '--offline', '--locked', '--release', '-p', 'opendac-sim', '--bin', 'opendac-sim',
      'tests::native_running_audio_realtime', '--', '--ignored', '--exact', '--nocapture',
    ], {
      cwd: root,
      env: { ...process.env, NANO_RX: image, OPENDAC_PLAYBACK_SECONDS: String(seconds) },
      stdio: ['ignore', file.fd, file.fd],
      windowsHide: true,
    });
    return await new Promise((done, reject) => {
      child.once('error', reject);
      child.once('close', (code, signal) => done({ code, signal }));
    });
  } finally {
    await file.close();
  }
}

function markdown(report) {
  const { analysis, ...metadata } = report;
  const details = JSON.stringify({ ...metadata, analysisErrors: analysis.errors }, null, 2)
    .split('\n').map((line) => `    ${line}`).join('\n');
  const rows = Object.entries(analysis.metrics).map(([name, metric]) =>
    `| ${name} | ${metric.value ?? 'unavailable'} | ${metric.limit.replaceAll('<', '&lt;')} | ${metric.status} |`);
  return [
    '# Desktop playback qualification', '', `Overall status **${report.status}**`, '',
    'Native simulator worker and simulated callback with a generated stereo WAV.',
    'OS audio devices and physical Nano output are outside this check.', '',
    details, '', '| Metric | Observed | Limit | Status |', '| --- | ---: | --- | --- |',
    ...rows, '',
  ].join('\n');
}

async function qualify(options) {
  const directory = await outputDirectory(options.out && resolve(options.out));
  const log = join(directory, 'playback.log');
  const image = process.env.NANO_RX ? resolve(process.env.NANO_RX) : null;
  const processors = cpus();
  const report = {
    schemaVersion: 1,
    device: 'desktop',
    suite: 'playback',
    measurement: 'simulated-native-callback',
    startedAt: new Date().toISOString(),
    requestedSeconds: options.seconds,
    label: options.label,
    host: {
      platform: process.platform, arch: process.arch, release: release(),
      cpu: processors[0]?.model ?? null, logicalCpus: processors.length, node: process.version,
    },
    source: null,
    image: { path: image, bytes: null, sha256: null },
    test: null,
    executionError: null,
  };
  let raw = '';
  try {
    report.source = { commit: git('rev-parse', 'HEAD'), dirty: Boolean(git('status', '--porcelain')) };
    if (!image) throw new Error('set NANO_RX to a linked player ELF or RX dump');
    report.image = await imageIdentity(image);
    report.test = await runTest(image, options.seconds, log);
    raw = await readFile(log, 'utf8');
    const after = await imageIdentity(image);
    if (report.image.sha256 !== after.sha256) throw new Error('NANO_RX changed during the run');
    if (report.test.code !== 0 || report.test.signal !== null) {
      throw new Error(`playback test exited with ${report.test.signal ?? report.test.code}`);
    }
  } catch (error) {
    report.executionError = error.message;
  }
  report.analysis = analyze(raw, options.seconds);
  report.status = !report.executionError && report.analysis.pass ? 'pass' : 'fail';
  for (const [name, content] of [
    ['report.json', `${JSON.stringify(report, null, 2)}\n`],
    ['report.md', markdown(report)],
  ]) {
    await writeFile(join(directory, name), content, { flag: 'wx', mode: 0o600 });
  }
  if (report.executionError) console.error('Playback test or setup failed. See the private report.');
  for (const line of metricLines(report.analysis)) console.log(line);
  const failed = Object.entries(report.analysis.metrics)
    .filter(([, metric]) => metric.status === 'fail').map(([name]) => name);
  if (failed.length) console.error(`Measurements outside their limits: ${failed.join(', ')}`);
  for (const error of report.analysis.errors) console.error(error);
  console.log(`Desktop playback qualification ${report.status}`);
  return report.status === 'pass' ? 0 : 1;
}

async function main(args) {
  if (args.length === 1 && args[0] === '--help') {
    console.log(usage);
    return 0;
  }
  try {
    return await qualify(parseArgs(args));
  } catch (error) {
    console.error(`qualify-playback: ${error.code ?? error.message}\n${usage}`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = await main(process.argv.slice(2));
}
