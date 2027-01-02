import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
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
  assert.equal(report.analysis.peqAvailability, 'not captured');
  assert.equal(report.analysis.playback.advancingPairs, 6);
  assert.equal(report.analysis.stacks.pspBytes, 6464);
  assert.deepEqual(readFileSync(join(out, 'trace.raw')), readFileSync(fixture));
  assert.match(readFileSync(join(out, 'report.md'), 'utf8'), /replay/);
});

test('replay PEQ1 and qualify the retired cascade through the player CLI', t => {
  const base = mkdtempSync(join(tmpdir(), 'nano-peq-replay-'));
  t.after(() => rmSync(base, { recursive: true, force: true }));
  const fixture = fileURLToPath(new URL('./tests/fixtures/virtual-nano-0514.trace', import.meta.url));
  const readings = readFileSync(fixture, 'utf8').trimEnd().split('\n');
  // Insert synthetic PEQ1 replies before this legacy trace's SD01, after the
  // skipped PRF1 sequence. Keep the rest of the linked capture intact.
  const stackTime = Number(readings.find(line => line.split(' ')[1].startsWith('01910e00')).split(' ')[0]);
  const peq = Buffer.alloc(64);
  peq.set([1, 0xa5, 14, 0]);
  peq.write('PEQ1', 4);
  const replay = join(base, 'peq.trace');
  const cli = fileURLToPath(new URL('./qualify.mjs', import.meta.url));

  function run(label, expectedExit, words, { opcode = 0xa5, missedDeadlines } = {}) {
    peq[1] = opcode;
    words.forEach((word, index) => peq.writeUInt32LE(word, 8 + index * 4));
    const trace = readings.flatMap(line => {
      const [time, hex] = line.split(' ');
      const reply = Buffer.from(hex, 'hex');
      const seq = reply.readUInt16LE(2);
      if (seq < 14) return [line];
      reply.writeUInt16LE(seq + 1, 2);
      const row = `${time} ${reply.toString('hex')}`;
      if (seq !== 14) return [row];
      const peqRow = `${time} ${peq.toString('hex')}`;
      if (missedDeadlines === undefined) return [peqRow, row];

      const profile = Buffer.alloc(64);
      profile.set([1, 0xa1, 13, 0]);
      profile.write('PRF1', 4);
      profile.fill(0xff, 8, 24);
      profile.writeUInt32LE(missedDeadlines, 20);
      return [`${time} ${profile.toString('hex')}`, peqRow, row];
    }).join('\n') + '\n';
    writeFileSync(replay, trace);
    const out = join(base, label);
    const result = spawnSync(process.execPath, [cli, '--suite', 'player',
      '--replay', replay, '--out', out, '--expect-peq-sections', '10'], { encoding: 'utf8' });
    assert.equal(result.status, expectedExit, result.stderr);
    assert.equal(readFileSync(join(out, 'trace.raw'), 'utf8'), trace);
    return {
      report: JSON.parse(readFileSync(join(out, 'report.json'), 'utf8')),
      markdown: readFileSync(join(out, 'report.md'), 'utf8'),
    };
  }

  const words = [48000, 23, 22, 21, 0xfffa0101, 150, 8000, 9000, 12, 20, 3,
    2, 1, 0xff030040];
  const wet = run('wet', 0, words);
  assert.equal(wet.report.status, 'pass');
  assert.equal(wet.report.analysis.profileSequenceSkipped, true);
  assert.deepEqual(wet.report.analysis.peq, {
    elapsedMs: stackTime,
    sequence: 14,
    rateHz: 48000, stagedRevision: 23, publishedRevision: 22, retiredRevision: 21,
    mode: 1, modeName: 'Wet', transitioning: true, retiredSections: 10, minPublishedFrames: null,
    peakSliceTicks: 150, peakBlockTicks: 8000, peakServiceTicks: 9000, peakPollGapUs: 12,
    peakPublishUs: 20, peakBlockedUs: 3, outputClips: 2, internalRails: 1,
    minRingAndStagingFrames: 64, deadlineMissFlag: true, underflows: 1, unavailablePublications: 255,
  });
  assert.match(wet.markdown, /retired Wet, 10 active sections at 48000 Hz/);

  const skipped = run('skipped', 1, words.with(4, 0xfff00103));
  assert.equal(skipped.report.status, 'fail');
  assert.match(skipped.report.analysis.failures[0], /Observed Skip with 0/);

  const partial = run('partial-cascade', 1, words.with(4, 0xfff60101));
  assert.match(partial.report.analysis.failures[0], /Observed Wet with 6/);

  const noSession = run('no-session', 1, Array(14).fill(0));
  assert.equal(noSession.report.status, 'incomplete');
  assert.equal(noSession.report.analysis.peqAvailability, 'no session');

  const idleWords = [0, 0, 0, 0, 0xfff00000, 0, 0, 0, 0, 0, 0, 0, 0, 0x1ffff];
  const idle = run('idle-no-eq', 1, idleWords, { missedDeadlines: 0xffffffff });
  assert.equal(idle.report.status, 'incomplete');
  assert.equal(idle.report.analysis.traceComplete, true);
  assert.equal(idle.report.analysis.peq, null);
  assert.deepEqual(idle.report.analysis.failures, []);
  assert.match(idle.markdown, /PEQ1 — unavailable \(no session\)/);
  assert.match(idle.markdown, /Missing PEQ1 evidence at the final playback rate/);

  const malformed = run('idle-with-underflow', 1, idleWords.with(13, 0x3ffff));
  assert.equal(malformed.report.status, 'fail');
  assert.match(malformed.report.analysis.failures[0], /invalid PEQ1 payload/);

  const missedDeadline = run('idle-with-missed-deadline', 1, idleWords, { missedDeadlines: 1 });
  assert.equal(missedDeadline.report.status, 'fail');
  assert.match(missedDeadline.report.analysis.failures[0], /PRF1 reports 1 missed deadline/);

  peq.fill(0, 4);
  const unsupported = run('unsupported', 1, Array(14).fill(0), { opcode: 0xff });
  assert.equal(unsupported.report.status, 'incomplete');
  assert.equal(unsupported.report.analysis.peqAvailability, 'unsupported');
});
