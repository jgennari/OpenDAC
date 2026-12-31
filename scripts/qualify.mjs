import { spawn, spawnSync } from 'node:child_process';
import { mkdir, mkdtemp, open, readFile, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const usage = `Usage:
  scripts/qualify.sh --device nano --suite player [--seconds 30] [--out DIR] [--label LABEL] [--expect-peq-sections N]
  scripts/qualify.sh --replay FILE --suite player [--out DIR] [--label LABEL] [--expect-peq-sections N]

  scripts/qualify.sh --device nano --suite usb-dac [options]
  scripts/qualify.sh --device nano --suite usb-file [options]
  scripts/qualify.sh --device desktop --suite playback [options]

Player capture duration is 1–3600 seconds. --out specifies a new directory.
By default a fresh private run directory is created under target/qualification.
The label is an operator note. Verify the installed firmware and unit separately.`;

function parseArgs(args) {
  const options = new Map();
  for (let index = 0; index < args.length; index += 2) {
    const name = args[index];
    const value = args[index + 1];
    if (!['--device', '--suite', '--seconds', '--out', '--label', '--replay', '--expect-peq-sections'].includes(name)) {
      throw new Error(`unknown option ${name}`);
    }
    if (options.has(name)) throw new Error(`duplicate option ${name}`);
    if (!value || value.startsWith('--')) throw new Error(`expected a value for ${name}`);
    options.set(name, value);
  }

  const device = options.get('--device');
  const replay = options.get('--replay');
  const suite = options.get('--suite');
  if (suite !== 'player') throw new Error('expected --suite player');
  if (replay && device) throw new Error('choose either --device nano or --replay FILE');
  if (!replay && device !== 'nano') throw new Error('expected --device nano or --replay FILE');
  if (replay && options.has('--seconds')) throw new Error('--seconds applies to device capture');

  const duration = options.get('--seconds') ?? '30';
  const seconds = Number(duration);
  if (!/^[0-9]+$/.test(duration) || seconds < 1 || seconds > 3600) {
    throw new Error('--seconds must be an integer from 1 to 3600');
  }

  const expectedSections = options.get('--expect-peq-sections');
  if (expectedSections !== undefined && !/^(?:[1-9]|10)$/.test(expectedSections)) {
    throw new Error('--expect-peq-sections must be an integer from 1 to 10');
  }
  return {
    device, replay, suite, seconds, out: options.get('--out'), label: options.get('--label'),
    expectedPeqSections: expectedSections === undefined ? null : Number(expectedSections),
  };
}

async function outputDirectory(out, mode) {
  if (out) {
    const directory = resolve(out);
    await mkdir(dirname(directory), { recursive: true, mode: 0o700 });
    await mkdir(directory, { mode: 0o700 });
    return directory;
  }

  const base = join(root, 'target', 'qualification');
  await mkdir(base, { recursive: true, mode: 0o700 });
  return mkdtemp(join(base, `${mode}-`));
}

async function capture(seconds, raw) {
  const child = spawn('cargo', [
    'run', '--offline', '--locked', '-p', 'opendac-sim', '--',
    '--device-qualify', String(seconds),
  ], { cwd: root, stdio: ['ignore', raw.fd, 'inherit'] });

  // Keep the wrapper alive to save the report when an operator interrupts capture.
  let interruptedBy;
  const forwardSignal = (signal) => {
    interruptedBy = signal;
    child.kill(signal);
  };
  process.on('SIGINT', forwardSignal);
  process.on('SIGTERM', forwardSignal);
  try {
    await new Promise((resolveCapture, rejectCapture) => {
      child.once('error', rejectCapture);
      child.once('close', (code, signal) => {
        const stopSignal = interruptedBy ?? signal;
        if (stopSignal) {
          rejectCapture(new Error(`capture interrupted by ${stopSignal}`));
        } else if (code === 0) {
          resolveCapture();
        } else {
          rejectCapture(new Error(`cargo exited with code ${code}`));
        }
      });
    });
  } finally {
    process.off('SIGINT', forwardSignal);
    process.off('SIGTERM', forwardSignal);
  }
}

async function qualify(options) {
  const mode = options.replay ? 'replay' : 'capture';
  const invocation = {
    mode,
    suite: options.suite,
    operatorLabel: options.label ?? null,
    ...(options.expectedPeqSections === null ? {} : { expectedPeqSections: options.expectedPeqSections }),
    ...(options.replay
      ? { replayFile: resolve(options.replay) }
      : { requestedDevice: options.device, requestedSeconds: options.seconds }),
  };
  const directory = await outputDirectory(options.out, mode);
  // Announce the location before capture so a partial trace can always be found.
  console.log(directory);
  const trace = join(directory, 'trace.raw');
  const raw = await open(trace, 'wx', 0o600);
  let acquisitionError = null;
  try {
    if (options.replay) await raw.writeFile(await readFile(invocation.replayFile));
    else await capture(options.seconds, raw);
  } catch (error) {
    acquisitionError = error.message;
    console.error(`qualify: ${acquisitionError}`);
  } finally {
    await raw.close();
  }

  let analysis = null;
  let analysisError = null;
  let details = '';
  try {
    const { analyze, markdown } = await import('./qualify-report.mjs');
    const result = analyze(await readFile(trace, 'utf8'), options.expectedPeqSections);
    if (!['pass', 'fail', 'incomplete'].includes(result?.status)) {
      throw new Error('qualification analyzer returned an invalid status');
    }
    details = markdown(result);
    analysis = result;
  } catch (error) {
    analysisError = error.message;
    console.error(`qualify: ${analysisError}`);
  }

  let status = analysis?.status ?? 'incomplete';
  if (acquisitionError && status === 'pass') status = 'incomplete';
  const report = { status, invocation, acquisitionError, analysisError, analysis };
  const runInfo = JSON.stringify({ ...invocation, acquisitionError, analysisError }, null, 2)
    .split('\n').map((line) => `    ${line}`).join('\n');
  const summary = `# Player qualification run\n\nOverall status **${status}**\n\nRun metadata\n\n${runInfo}\n\n`;
  await writeFile(join(directory, 'report.json'), `${JSON.stringify(report, null, 2)}\n`, {
    flag: 'wx', mode: 0o600,
  });
  await writeFile(join(directory, 'report.md'), summary + details, { flag: 'wx', mode: 0o600 });
  return status === 'pass' ? 0 : 1;
}

async function main(args) {
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) {
    console.log(usage);
    return 0;
  }

  // Each additional suite validates its complete argument list, including
  // device, duplicated flags and replay support, before accessing hardware.
  const index = args.indexOf('--suite');
  const suite = index < 0 ? undefined : args[index + 1];
  if (['usb-dac', 'usb-file', 'playback'].includes(suite)) {
    const script = join(root, 'scripts', 'qualify-' + suite + '.mjs');
    const child = spawnSync(process.execPath, [script, ...args], { stdio: 'inherit' });
    if (child.error) console.error('qualify:', child.error.message);
    return child.status ?? 1;
  }

  let options;
  try {
    options = parseArgs(args);
  } catch (error) {
    console.error(`qualify: ${error.message}\n${usage}`);
    return 2;
  }
  try {
    return await qualify(options);
  } catch (error) {
    console.error(`qualify: ${error.message}`);
    return 1;
  }
}

process.exitCode = await main(process.argv.slice(2));
