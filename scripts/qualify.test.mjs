import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
  copyFile, mkdir, mkdtemp, readFile, rm, stat, writeFile,
} from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const target = fileURLToPath(new URL('../target/', import.meta.url));

async function fixture(t) {
  await mkdir(target, { recursive: true });
  const root = await mkdtemp(join(target, 'qualify-test-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const scripts = join(root, 'scripts');
  const bin = join(root, 'bin');
  await mkdir(scripts);
  await mkdir(bin);
  for (const file of ['qualify.sh', 'qualify.mjs']) {
    await copyFile(new URL(file, import.meta.url), join(scripts, file));
  }
  await writeFile(join(scripts, 'qualify-report.mjs'), `
    export function analyze(trace) {
      const status = trace.includes('fault') ? 'fail' : trace.includes('end') ? 'pass' : 'incomplete';
      return { status, hardwareIdentity: trace.includes('device-id') ? 'device-id' : null };
    }
    export function markdown(report) {
      return '# Trace analysis\\n\\nObserved hardware: ' + report.hardwareIdentity + '\\n';
    }
  `);
  await writeFile(join(bin, 'cargo'), `#!/bin/sh
printf '%s\\n' "$PWD" "$@" >&2
printf '%s' "$QUALIFY_TEST_TRACE"
exit "$QUALIFY_TEST_EXIT"
`, { mode: 0o700 });

  return {
    root,
    run(args, env = {}) {
      return spawnSync(join(scripts, 'qualify.sh'), args, {
        cwd: scripts,
        encoding: 'utf8',
        env: { ...process.env, PATH: `${bin}:${process.env.PATH}`,
          QUALIFY_TEST_TRACE: 'device-id\nend\n', QUALIFY_TEST_EXIT: '0', ...env },
        timeout: 5000,
      });
    },
  };
}

const capture = ['--device', 'nano', '--suite', 'player'];

async function artifacts(result) {
  assert.ifError(result.error);
  const directory = result.stdout.trim();
  const paths = ['trace.raw', 'report.json', 'report.md'].map((file) => join(directory, file));
  assert.equal((await stat(directory)).mode & 0o077, 0);
  for (const file of paths) assert.equal((await stat(file)).mode & 0o077, 0);
  const [raw, json, markdown] = await Promise.all(paths.map((file) => readFile(file)));
  return { directory, raw, report: JSON.parse(json), markdown: markdown.toString() };
}

test('capture defaults to 30 seconds, isolates stderr and creates a fresh private directory', async (t) => {
  const { root, run } = await fixture(t);
  const result = run([...capture, '--label', 'Operator note']);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.stderr.trimEnd().split('\n'), [
    root, 'run', '--offline', '--locked', '-p', 'opendac-sim', '--', '--device-qualify', '30',
  ]);
  const { directory, raw, report, markdown } = await artifacts(result);
  assert.ok(directory.startsWith(join(root, 'target', 'qualification', 'capture-')));
  assert.equal(raw.toString(), 'device-id\nend\n');
  assert.deepEqual(report.invocation, {
    mode: 'capture', suite: 'player', operatorLabel: 'Operator note',
    requestedDevice: 'nano', requestedSeconds: 30,
  });
  assert.equal(report.status, 'pass');
  assert.equal(report.analysis.hardwareIdentity, 'device-id');
  assert.match(markdown, /"operatorLabel": "Operator note"/);
  assert.match(markdown, /Observed hardware: device-id/);
  const second = run(capture);
  assert.equal(second.status, 0);
  assert.notEqual(second.stdout.trim(), directory);
});

test('replay preserves source bytes, skips cargo and uses a fresh caller-relative output', async (t) => {
  const { root, run } = await fixture(t);
  const input = join(root, 'input.raw');
  const data = Buffer.concat([Buffer.from('device-id\nfault\n'), Buffer.from([0xff])]);
  await writeFile(input, data);
  const args = ['--replay', '../input.raw', '--suite', 'player', '--out', '../runs/replayed'];
  const result = run(args);
  assert.equal(result.status, 1);
  assert.equal(result.stderr, '');
  const { directory, raw, report, markdown } = await artifacts(result);
  assert.equal(directory, join(root, 'runs', 'replayed'));
  assert.deepEqual(raw, data);
  assert.deepEqual(report.invocation, {
    mode: 'replay', suite: 'player', operatorLabel: null, replayFile: input,
  });
  assert.equal(report.analysis.hardwareIdentity, 'device-id');
  assert.equal(report.status, 'fail');
  assert.match(markdown, /"mode": "replay"/);
  const collision = run(args);
  assert.equal(collision.status, 1);
  assert.match(collision.stderr, /EEXIST/);
  assert.deepEqual(await readFile(join(directory, 'trace.raw')), data);
});

test('capture error keeps bytes and prevents a passing analysis from qualifying the run', async (t) => {
  const { run } = await fixture(t);
  const result = run([...capture, '--seconds', '3600'], { QUALIFY_TEST_EXIT: '9' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /--device-qualify\n3600\nqualify: cargo exited with code 9/);
  const { raw, report, markdown } = await artifacts(result);
  assert.equal(raw.toString(), 'device-id\nend\n');
  assert.equal(report.analysis.status, 'pass');
  assert.equal(report.status, 'incomplete');
  assert.match(markdown, /Overall status \*\*incomplete\*\*/);
  assert.match(markdown, /cargo exited with code 9/);
});

test('incomplete analysis exits nonzero even when cargo succeeds', async (t) => {
  const { run } = await fixture(t);
  const result = run([...capture, '--seconds', '1'], { QUALIFY_TEST_TRACE: 'partial' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /--device-qualify\n1\n/);
  const { raw, report } = await artifacts(result);
  assert.equal(raw.toString(), 'partial');
  assert.equal(report.acquisitionError, null);
  assert.equal(report.status, 'incomplete');
});

test('invalid arguments exit before creating a run or starting cargo', async (t) => {
  const { run } = await fixture(t);
  for (const args of [
    [],
    ['--device', 'other', '--suite', 'player'],
    ['--device', 'nano', '--suite', 'other'],
    [...capture, '--seconds', '0'],
    [...capture, '--seconds', '3601'],
    [...capture, '--seconds', '1.5'],
    [...capture, '--seconds', '1', '--seconds', '2'],
    [...capture, '--label'],
    [...capture, '--replay', 'input.raw'],
    ['--replay', 'input.raw', '--suite', 'player', '--seconds', '30'],
  ]) {
    const result = run(args);
    assert.equal(result.status, 2, args.join(' '));
    assert.equal(result.stdout, '');
    assert.match(result.stderr, /Usage:/);
  }
});

test('cargo spawn failure leaves an empty trace and an incomplete report', async (t) => {
  const { root } = await fixture(t);
  const result = spawnSync(process.execPath, [join(root, 'scripts', 'qualify.mjs'), ...capture], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, PATH: join(root, 'missing') },
    timeout: 5000,
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /spawn cargo ENOENT/);
  const { raw, report } = await artifacts(result);
  assert.equal(raw.length, 0);
  assert.equal(report.status, 'incomplete');
  assert.match(report.acquisitionError, /spawn cargo ENOENT/);
});

test('dispatch preserves suite arguments, working directory and failure status', async (t) => {
  const { root, run } = await fixture(t);
  for (const suite of ['usb-dac', 'usb-file', 'playback']) {
    const dir = join(root, 'scripts');
    await writeFile(join(dir, 'qualify-' + suite + '.mjs'), `
      console.log(JSON.stringify([process.cwd(), ...process.argv.slice(2)]));
      process.exitCode = 7;
    `);
    const args = ['--device', suite === 'playback' ? 'desktop' : 'nano',
      '--suite', suite, '--label', 'a label', '--out', '../reports'];
    const result = run(args);
    assert.equal(result.status, 7, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout), [dir, ...args]);
  }
});
