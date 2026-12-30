#!/usr/bin/env node
import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { arch, hostname, platform, release } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';

const root = fileURLToPath(new URL('../', import.meta.url));
const run = promisify(execFile);
const sampleRate = 48_000;
const targetSeconds = 1800;
const startupAllowanceMs = 10_000;
const transitionTimeoutMs = 120_000;
const maximumPollGapMs = 4000;
const queueCapacity = 256;
const queuePrefill = 144;
const counterNames = [
  'routeStarts', 'acceptedPackets', 'acceptedFrames', 'invalidPackets', 'queueOverflows',
  'minQueueFrames', 'maxQueueFrames', 'driftInsertions', 'driftRemovals', 'underruns',
  'outputFrames', 'prefillFrames', 'stopReason', 'firmwareError',
];
const stopReasons = ['none', 'exit', 'USB stream ended', 'packet timeout', 'route fault', 'DAC or USB unavailable'];
const usage = `Usage:
  node scripts/qualify-usb-dac.mjs --device nano --suite usb-dac [--seconds N] [--out DIR] [--label LABEL]
  node scripts/qualify-usb-dac.mjs --replay FILE [--suite usb-dac] [--out DIR]

Capture defaults to 1800 seconds. Use the original report.json for replay.`;

function parseArgs(args) {
  const options = new Map();
  for (let index = 0; index < args.length; index += 2) {
    const [name, value] = args.slice(index, index + 2);
    if (!['--device', '--suite', '--seconds', '--out', '--label', '--replay'].includes(name)) {
      throw new Error(`unknown option ${name}`);
    }
    if (options.has(name)) throw new Error(`duplicate option ${name}`);
    if (!value?.trim() || value.startsWith('--')) throw new Error(`expected a value for ${name}`);
    options.set(name, value);
  }
  const replay = options.get('--replay');
  const suite = options.get('--suite');
  const device = options.get('--device');
  if (replay) {
    if (device || options.has('--seconds') || options.has('--label') || (suite && suite !== 'usb-dac')) {
      throw new Error('replay preserves the original device, duration, and firmware label');
    }
  } else if (device !== 'nano' || suite !== 'usb-dac') {
    throw new Error('expected --device nano --suite usb-dac or --replay FILE');
  }
  const duration = options.get('--seconds') ?? String(targetSeconds);
  const seconds = Number(duration);
  if (!/^\d+$/.test(duration) || seconds < 1 || seconds > 3600) {
    throw new Error('--seconds must be an integer from 1 to 3600');
  }
  return { replay, seconds, out: options.get('--out'), label: options.get('--label') ?? null };
}

function snapshot(data) {
  const u32 = (value) => Number.isInteger(value) && value >= 0 && value <= 0xffffffff;
  if (data?.tag !== 'DAC1' || !u32(data.uptimeMs) || !Array.isArray(data.counters)
      || data.counters.length !== counterNames.length || !counterNames.every((_, i) => u32(data.counters[i]))) {
    throw new Error('invalid DAC1 snapshot');
  }
  return Object.fromEntries(counterNames.map((name, i) => [name, data.counters[i]]));
}

function checkTimeline(evidence) {
  const { baseline, observations, signalMs, final, requestedSeconds } = evidence;
  const validTime = (ms) => Number.isSafeInteger(ms) && ms >= 0;
  if (!validTime(baseline?.ms) || !validTime(signalMs) || !validTime(final?.ms)
      || !Array.isArray(observations) || observations.length < 2) {
    throw new Error('missing Control baseline, disconnect, stop signal, return, or final snapshot');
  }
  let previousMs = baseline.ms;
  for (const [index, observation] of observations.entries()) {
    const returned = index === observations.length - 1;
    if (!validTime(observation?.ms) || observation.ms <= previousMs || typeof observation.present !== 'boolean'
        || (returned && !observation.present)) {
      throw new Error('invalid Control observation sequence');
    }
    if (observation.ms - previousMs > maximumPollGapMs) throw new Error('gap in Control observations');
    previousMs = observation.ms;
  }
  const firstAbsent = observations.findIndex(({ present }) => !present);
  const signalledAbsent = observations.findLast(({ ms, present }) => ms <= signalMs && !present);
  const returned = observations.at(-1);
  if (firstAbsent < 0 || observations.slice(firstAbsent, -1).some(({ present }) => present)
      || observations[firstAbsent].ms - baseline.ms > transitionTimeoutMs
      || !signalledAbsent || signalMs - signalledAbsent.ms > maximumPollGapMs) {
    throw new Error('Control did not stay absent through the stop signal');
  }
  const absent = observations[firstAbsent];
  if (signalledAbsent.ms - absent.ms < requestedSeconds * 1000 + startupAllowanceMs
      || returned.ms <= signalMs || returned.ms - signalMs > transitionTimeoutMs
      || final.ms < returned.ms || final.ms - returned.ms > 5000) {
    throw new Error('Control return or final DAC1 read occurred outside the capture window');
  }
  return {
    absentMs: returned.ms - absent.ms,
    maximumVisitMs: returned.ms - (observations[firstAbsent - 1]?.ms ?? baseline.ms),
  };
}

export function analyze(evidence) {
  let metrics = null;
  try {
    if (evidence?.version !== 1 || evidence.suite !== 'usb-dac' || evidence.device !== 'nano'
        || !Number.isInteger(evidence.requestedSeconds) || evidence.requestedSeconds < 1
        || evidence.requestedSeconds > 3600
        || !['hostname', 'platform', 'release', 'arch'].every((key) => (
          typeof evidence.host?.[key] === 'string' && evidence.host[key].trim()
        )) || (evidence.firmwareLabel !== null
          && (typeof evidence.firmwareLabel !== 'string' || !evidence.firmwareLabel.trim()))) {
      throw new Error('invalid capture metadata');
    }
    if (evidence.acquisitionError !== null) {
      if (typeof evidence.acquisitionError !== 'string' || !evidence.acquisitionError.trim()) {
        throw new Error('invalid acquisition status');
      }
      throw new Error(evidence.acquisitionError);
    }
    const baseline = snapshot(evidence.baseline?.snapshot);
    const counters = snapshot(evidence.final?.snapshot);
    const { absentMs, maximumVisitMs } = checkTimeline(evidence);
    const hostMs = evidence.final.ms - evidence.baseline.ms;
    const uptimeMs = evidence.final.snapshot.uptimeMs - evidence.baseline.snapshot.uptimeMs;
    if (uptimeMs <= 0 || Math.abs(uptimeMs - hostMs) > Math.max(3000, hostMs * 0.01)) {
      throw new Error('Control uptime is inconsistent with the observed visit');
    }
    if (counterNames.every((name) => counters[name] === 0)) {
      throw new Error('DAC1 contains no recorded visit');
    }
    if (counterNames.every((name) => baseline[name] === counters[name])) {
      throw new Error('DAC1 counters are unchanged from the Control baseline');
    }
    const { acceptedPackets, acceptedFrames, outputFrames, prefillFrames, minQueueFrames,
      maxQueueFrames, driftInsertions, driftRemovals } = counters;
    const outputSeconds = outputFrames / sampleRate;
    const steadySeconds = (outputFrames - prefillFrames) / sampleRate;
    if (prefillFrames > outputFrames || minQueueFrames > maxQueueFrames
        || acceptedFrames < acceptedPackets || acceptedFrames > acceptedPackets * 49
        || outputSeconds * 1000 > maximumVisitMs * 1.01 + 1000
        || driftInsertions + driftRemovals > Math.floor((outputFrames - prefillFrames) / 256)
        || counters.stopReason >= stopReasons.length) {
      throw new Error('DAC1 counters are inconsistent with the wire contract or capture window');
    }
    const packetRateHz = outputSeconds > 0 ? acceptedPackets / outputSeconds : null;
    metrics = {
      ...counters, queueCapacity, queuePrefill, absentSeconds: absentMs / 1000,
      outputSeconds, prefillSeconds: prefillFrames / sampleRate, steadySeconds, packetRateHz,
      netInsertedFrames: driftInsertions - driftRemovals, upstreamPacketDrops: null,
      stop: stopReasons[counters.stopReason],
    };
    const failures = [];
    if (counters.routeStarts !== 1) failures.push('expected exactly one route start');
    if (![1, 2].includes(counters.stopReason)) failures.push(`unexpected stop reason: ${metrics.stop}`);
    if (counters.firmwareError || counters.invalidPackets || counters.queueOverflows || counters.underruns) {
      failures.push('firmware reported errors, invalid packets, queue overflows, or underruns');
    }
    if (maxQueueFrames < queuePrefill || maxQueueFrames > queueCapacity) failures.push('queue outside expected bounds');
    if (counters.underruns === 0 && outputFrames - prefillFrames - metrics.netInsertedFrames > acceptedFrames) {
      failures.push('reported PCM consumption exceeds accepted frames');
    }
    if (packetRateHz === null || packetRateHz < 950 || packetRateHz > 1050) {
      failures.push('average accepted packet rate outside 950–1050 Hz');
    }
    if (failures.length) return { outcome: 'fail', reasons: failures, metrics };
    const requiredSeconds = Math.max(targetSeconds, evidence.requestedSeconds);
    if (steadySeconds < requiredSeconds) {
      return { outcome: 'incomplete', reasons: [`requires at least ${requiredSeconds} nominal steady seconds`], metrics };
    }
    return { outcome: 'pass', reasons: [], metrics };
  } catch (error) {
    return { outcome: 'incomplete', reasons: [error.message], metrics };
  }
}

async function capture(evidence, signal) {
  const binary = join(resolve(root, process.env.CARGO_TARGET_DIR || 'target'), 'debug',
    process.platform === 'win32' ? 'opendac-sim.exe' : 'opendac-sim');
  const start = performance.now();
  const now = () => Math.floor(performance.now() - start);
  async function query(...args) {
    const { stdout } = await run(binary, ['--device-dac', ...args], {
      cwd: root, timeout: 5000, signal, maxBuffer: 8192, windowsHide: true,
    });
    return JSON.parse(stdout);
  }
  async function readSnapshot() {
    const data = await query();
    snapshot(data);
    return { ms: now(), snapshot: data };
  }
  async function observe() {
    await delay(500, undefined, { signal });
    const { present } = await query('--presence');
    if (typeof present !== 'boolean') throw new Error('invalid Control presence response');
    const observation = { ms: now(), present };
    if (observation.ms - (evidence.observations.at(-1)?.ms ?? evidence.baseline.ms) > maximumPollGapMs) {
      throw new Error('gap in Control observations');
    }
    evidence.observations.push(observation);
    return observation;
  }

  evidence.baseline = await readSnapshot();
  console.error('Control verified. Switch the Nano to USB DAC manually and start continuous 48 kHz stereo playback now.');
  let observation;
  do {
    observation = await observe();
    if (observation.ms - evidence.baseline.ms > transitionTimeoutMs) throw new Error('Control did not disconnect in time');
  } while (observation.present);
  const signalAt = observation.ms + evidence.requestedSeconds * 1000 + startupAllowanceMs;
  console.error('Control disconnected. Keep playback running until the return prompt.');
  while (observation.ms < signalAt) {
    observation = await observe();
    if (observation.present) throw new Error('Control returned before the stop signal');
  }

  evidence.signalMs = now();
  console.error('\x07Return the Nano to USB Control now, then stop host playback.');
  do {
    observation = await observe();
    if (observation.ms - evidence.signalMs > transitionTimeoutMs) throw new Error('Control did not return in time');
  } while (!observation.present);
  evidence.final = await readSnapshot();
}

async function outputDirectory(out) {
  if (out) {
    const directory = resolve(out);
    await mkdir(dirname(directory), { recursive: true, mode: 0o700 });
    await mkdir(directory, { mode: 0o700 });
    return directory;
  }
  const base = join(root, 'target', 'qualification');
  await mkdir(base, { recursive: true, mode: 0o700 });
  return mkdtemp(join(base, 'usb-dac-'));
}

function markdown({ mode, evidence, outcome, reasons, metrics }) {
  const details = JSON.stringify({
    mode,
    firmwareLabel: evidence?.firmwareLabel ?? null,
    host: evidence?.host ?? null,
    capturedAt: evidence?.capturedAt ?? null,
    requestedSeconds: evidence?.requestedSeconds ?? null,
    targetSeconds,
    reasons,
    metrics,
  }, null, 2).split('\n').map((line) => `    ${line}`).join('\n');
  return `# Nano USB DAC qualification\n\nOutcome **${outcome}**\n\n${details}\n\n`
    + 'Durations use a nominal 48 kHz frame clock. Packet rate is accepted packets per nominal output second. '
    + 'Queue overflows count discards of buffered PCM. USB losses before the queue and analog output are unmeasured.\n';
}

async function qualify(options) {
  const directory = await outputDirectory(options.out);
  console.log(directory);
  let evidence;
  let replayError;
  if (options.replay) {
    try {
      ({ evidence } = JSON.parse(await readFile(options.replay, 'utf8')));
    } catch (error) {
      replayError = `could not read replay evidence: ${error.message}`;
    }
  } else {
    evidence = {
      version: 1, suite: 'usb-dac', device: 'nano', firmwareLabel: options.label,
      host: { hostname: hostname(), platform: platform(), release: release(), arch: arch() },
      capturedAt: new Date().toISOString(), requestedSeconds: options.seconds,
      acquisitionError: null, baseline: null, observations: [], signalMs: null, final: null,
    };
    const controller = new AbortController();
    const stop = (name) => controller.abort(new Error(`capture interrupted by ${name}`));
    process.on('SIGINT', stop);
    process.on('SIGTERM', stop);
    try {
      await capture(evidence, controller.signal);
      controller.signal.throwIfAborted();
    } catch (error) {
      evidence.acquisitionError = (controller.signal.reason ?? error).message;
    } finally {
      process.off('SIGINT', stop);
      process.off('SIGTERM', stop);
    }
  }
  const result = replayError
    ? { outcome: 'incomplete', reasons: [replayError], metrics: null }
    : analyze(evidence);
  const report = { mode: options.replay ? 'replay' : 'capture', ...result, evidence: evidence ?? null };
  const fileOptions = { flag: 'wx', mode: 0o600 };
  await writeFile(join(directory, 'report.json'), `${JSON.stringify(report, null, 2)}\n`, fileOptions);
  await writeFile(join(directory, 'report.md'), markdown(report), fileOptions);
  console.error(`USB DAC outcome: ${result.outcome}${result.reasons.length ? ` (${result.reasons.join('; ')})` : ''}`);
  return result.outcome === 'pass' ? 0 : 1;
}

async function main(args) {
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) {
    console.log(usage);
    return 0;
  }
  let options;
  try {
    options = parseArgs(args);
  } catch (error) {
    console.error(`qualify-usb-dac: ${error.message}\n${usage}`);
    return 2;
  }
  try {
    return await qualify(options);
  } catch (error) {
    console.error(`qualify-usb-dac: ${error.message}`);
    return 1;
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  process.exitCode = await main(process.argv.slice(2));
}
