import assert from "node:assert/strict";
import test from "node:test";
import { analyze, markdown } from "./qualify-report.mjs";

function reportBytes(opcode, signature, words = [], offset = 8) {
  const data = Buffer.alloc(64);
  data[0] = 1;
  data[1] = opcode;
  if (signature) data.write(signature, 4);
  words.forEach((word, i) => data.writeUInt32LE(word, offset + i * 4));
  return data;
}

function health(uptime) {
  const data = reportBytes(0x84, null, [uptime, 2, 3], 4);
  data.set([3, 1, 0x43, 0x13, 0x10], 16);
  return data;
}

function crash(words = []) {
  return reportBytes(0x9a, null, words, 4);
}

function power() {
  return reportBytes(0x9c, "PWR1");
}

function route() {
  const data = reportBytes(0x95, "NTC1");
  data[8] = 2;
  return data;
}

function sample(phase, frames, { rate = 48000, total = 0, fault = 0,
  underflows = 0, cleanup = 0, render = 0, detail = 0 } = {}) {
  return reportBytes(0x94, "NTV1", [phase, rate, frames, total, fault, 1,
    underflows, 0x15001337, 0, cleanup, 20, 2, render, detail]);
}

function profile(words = [30, 0, 0xffffffff, 0]) {
  return reportBytes(0xa1, "PRF1", words);
}

function stacks() {
  return reportBytes(0x91, "SD01", [0, 4616], 56);
}

function capture(samples = [sample(2, 480), sample(2, 5280), sample(4, 5760)], optional = []) {
  return [health(1000), crash(), power(), route(), ...samples,
    ...optional, health(2000), crash(), power()];
}

function trace(replies, { elapsed = i => i * 100, skipAt = -1, separator = "\n" } = {}) {
  let sequence = 1;
  return replies.map((data, i) => {
    if (i === skipAt) sequence++;
    const bytes = Buffer.from(data);
    bytes.writeUInt16LE(sequence++ & 0xffff, 2);
    return `${elapsed(i)} ${bytes.toString("hex")}`;
  }).join(separator);
}

test("decodes clean evidence and distinguishes zero, unknown and unavailable", () => {
  const result = analyze(trace(capture(undefined, [profile(), stacks()]), { separator: "\r\n" }) + "\r\n");
  assert.equal(result.status, "pass");
  assert.equal(result.traceComplete, true);
  assert.deepEqual(JSON.parse(JSON.stringify(result)), result);
  assert.equal(result.before.health.dacId, "431310");
  assert.equal(result.uptimeDeltaMs, 1000);
  assert.equal(result.route.name, "codec IRQ");
  assert.equal(result.playback.advancingPairs, 1);
  assert.equal(result.playback.finalSample.frames, 5760);
  assert.equal(result.samples[0].expectedFrames, null);
  assert.equal(result.samples[0].minFifoWords, 21);
  assert.equal(result.samples[0].peakRearmTicks, 0x1337);
  assert.equal(result.metrics.worstSdReadUs, 0);
  assert.equal(result.metrics.minReadyAudioUs, null);
  assert.equal(result.metrics.missedDeadlines, 0);
  assert.equal(result.stacks.mspBytes, 0);
  assert.match(markdown(result), /Worst SD read — 0 µs/);
  assert.match(markdown(result), /Minimum ready audio — unavailable/);
  assert.match(markdown(result), /MSP 0 B, PSP 4616 B/);
  assert.match(markdown(result), /## Manual checks\n\n- \[ \]/);
});

test("optional reports may be absent and only PRF1's sequence slot can be skipped", () => {
  for (const optional of [[], [stacks()]]) {
    const result = analyze(trace(capture(undefined, optional), { skipAt: 7 }));
    assert.equal(result.status, "pass");
    assert.equal(result.profileSequenceSkipped, true);
    assert.equal(result.metrics, null);
    assert.match(markdown(result), /PRF1 — unavailable \(one skipped request\)/);
  }
  const noOptional = analyze(trace(capture()));
  assert.equal(noOptional.status, "pass");
  assert.equal(noOptional.stacks, null);
  for (const skipAt of [0, 4, 5, 8]) {
    assert.match(analyze(trace(capture(), { skipAt })).failures[0], /expected sequence/);
  }
  assert.equal(analyze(trace(capture(undefined, [profile()]), { skipAt: 7 })).status, "fail");
});

test("an idle, single-sample or still-playing capture cannot pass", () => {
  for (const samples of [
    [sample(0, 0, { rate: 0 }), sample(0, 0, { rate: 0 })],
    [sample(4, 5760)],
    [sample(2, 1), sample(2, 2)],
    [sample(2, 4, { rate: 44100 }), sample(2, 5), sample(4, 5760)],
  ]) {
    assert.equal(analyze(trace(capture(samples))).status, "incomplete");
  }
});

test("each clean prefix is incomplete, including cuts through the closing checks", () => {
  const replies = capture(undefined, [profile(), stacks()]);
  for (let count = 0; count < replies.length; count++) {
    const result = analyze(trace(replies.slice(0, count)));
    assert.equal(result.status, "incomplete", `prefix of ${count} reports`);
    assert.equal(result.traceComplete, false);
  }
});

test("shows accumulated flat playing intervals and requires pause context for sustained holds", () => {
  const samples = [sample(2, 480), sample(2, 480), sample(2, 480), sample(2, 960), sample(4, 1440)];
  const result = analyze(trace(capture(samples), { elapsed: i => i * 500 }));
  assert.equal(result.status, "incomplete");
  assert.deepEqual(result.playback.flatIntervals, [{ fromMs: 2000, toMs: 3000, frames: 480 }]);
  assert.match(markdown(result), /pauses or stalls/);
  const shortHold = analyze(trace(capture(samples)));
  assert.equal(shortHold.status, "pass");
  assert.equal(shortHold.playback.flatIntervals.length, 1);
});

test("retains fault evidence from earlier samples and reports missed deadlines", () => {
  const samples = [sample(2, 480), sample(6, 5280, {
    fault: 63, cleanup: 11, underflows: 2, render: 0x030a, detail: 0x633f3ab4,
  }), sample(4, 5760)];
  const result = analyze(trace(capture(samples, [profile([0, 0, 0, 4])])));
  assert.equal(result.status, "fail");
  assert.match(result.failures[0], /quarantined, first fault 63, 2 DMA underflow/);
  assert.match(result.failures[1], /4 missed deadline/);
  assert.deepEqual(result.samples[1].codecUpdate,
    { deadlineExpired: true, transfer: 3, originalFault: 63, elapsedUs: 15028 });
  assert.match(markdown(result), /halt gate DMA FIFO empty/);
  assert.equal(analyze(trace(capture(samples).slice(0, 6))).status, "fail");
});

test("checks health, crash and power independently at both endpoints", () => {
  const replies = capture();
  replies[1] = crash([0x01605200, 1 << 7, 0x40000000, 1234, 5678,
    10, 20, 0, 0, 0, 0, 0, 0, 0x03000100]);
  replies[2][8] = 1;
  replies[2][9] = 1;
  replies[7] = health(200);
  replies[7][16] = 1;
  replies[7][20] = 0x11;
  const result = analyze(trace(replies));
  assert.equal(result.status, "fail");
  assert.equal(result.before.crash.panic, true);
  assert.equal(result.before.crash.modeName, "Live Signal Tools");
  assert.equal(result.before.crash.mmfar, 1234);
  assert.equal(result.before.crash.bfar, null);
  assert.equal(result.before.crash.panicReturnAddress, 0x03000100);
  assert.equal(result.before.power.blocked, true);
  assert.ok(result.failures.some(item => item.includes("uptime decreased")));
  assert.ok(result.failures.some(item => item.includes("health flags changed")));
});

test("reports the optional retired CAL stack watermark", () => {
  const reply = stacks();
  reply.write("CAL1", 44, "ascii");
  reply.writeUInt32LE(3940, 48);
  const result = analyze(trace(capture(undefined, [profile(), reply])));
  assert.equal(result.stacks.calBytes, 3940);
  assert.match(markdown(result), /PSP 4616 B, CAL 3940 B/);

  reply.writeUInt32LE(8196, 48);
  assert.match(analyze(trace(capture(undefined, [profile(), reply]))).failures[0], /invalid CAL stack watermark/);
});

test("rejects invalid text, time, headers, signatures, order and active stacks", () => {
  const clean = trace(capture());
  for (const invalid of [clean.replace("0 ", "-1 "), clean.replace("0 ", "0.1 "),
    clean.replace("0 ", "9007199254740992 "), clean.replace("0 ", "0  "),
    clean.replace("\n100 ", "\n\n100 "), clean.replace("\n200 ", "\n99 "),
    clean.replace("0 01", "0 02"), clean.replace("0 01", "0 0g"),
    clean.slice(0, -1), clean + "\n" + clean.split("\n")[0]]) {
    assert.equal(analyze(invalid).status, "fail");
  }
  const wrongSignature = sample(2, 480);
  wrongSignature[4] |= 0x80;
  assert.match(analyze(trace(capture([wrongSignature]))).failures[0], /NTV1 signature/);
  const duplicate = analyze(trace(capture(undefined, [profile(), profile()])));
  assert.equal(duplicate.status, "fail");
  const wrongOrder = capture(undefined, [stacks(), profile()]);
  assert.equal(analyze(trace(wrongOrder)).status, "fail");
  const active = analyze(trace(capture([sample(2, 480), sample(2, 960)], [stacks()])));
  assert.match(active.failures[0], /requires an idle or finished/);
});

test("retain final stack evidence after a failed playback session", () => {
  const result = analyze(trace(capture([sample(5, 0, { fault: 16 })], [stacks()])));
  assert.equal(result.status, "fail");
  assert.equal(result.traceComplete, true);
  assert.equal(result.stacks.pspBytes, 4616);
  assert.equal(result.after.health.flags, 3);
});

test("validates PEQ1 framing, payload and position after the last NTV1", () => {
  const wet = reportBytes(0xa5, "PEQ1", [48000, 3, 2, 1, 0xfffa0001]);
  const unsupported = reportBytes(0xff);
  const malformedError = reportBytes(0xff, "PEQ1");
  const dryWithSections = reportBytes(0xa5, "PEQ1", [48000, 1, 1, 1, 0xa0002]);
  const badSignature = reportBytes(0xa5, "PEQ2");
  for (const optional of [[wet, wet], [wet, profile()], [stacks(), wet], [malformedError],
    [dryWithSections], [badSignature]]) {
    assert.equal(analyze(trace(capture(undefined, optional))).status, "fail");
  }

  const old = analyze(trace(capture(undefined, [profile(), unsupported, stacks()])));
  assert.equal(old.status, "pass");
  assert.equal(old.peqAvailability, "unsupported");
  assert.equal(old.peq, null);
  assert.match(markdown(old), /PEQ1 — unavailable \(unsupported\)/);

  const mismatchedRate = analyze(trace(capture(undefined, [
    reportBytes(0xa5, "PEQ1", [44100, 3, 2, 1, 0xfffa0001]),
  ])), 10);
  assert.equal(mismatchedRate.status, "incomplete");
});
