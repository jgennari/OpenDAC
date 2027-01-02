const PHASES = ["idle", "opening", "playing", "closing", "finished", "failed",
  "quarantined", "retiring"];
const ROUTES = ["direct codec", "digital-only", "codec IRQ"];
const PEQ_MODES = ["Off", "Wet", "Dry", "Skip", "Error"];
const POWER_STAGES = ["running", "silencing audio", "finishing storage",
  "blanking display", "quiesced"];
const WORKER_STATES = ["starting", "running", "end", "stopped",
  "source fault", "decode fault", "protocol fault"];
const HALT_GATES = ["none recorded", "natural silent drain", "suspend acknowledgement",
  "DMA FIFO empty", "channel disable", "I²S request disable", "serializer stop",
  "I²S clear self-reset", "I²S FIFO empty", "TX underrun clear", "DMA event clear",
  "DMA global config restore"];
const CRASH_MODES = ["startup", "USB Control", "Music", "USB DAC", "USB File",
  "Live Signal Tools", "SD remount", "quiescent"];
const CRASH_AUDIO = ["TX running", "TX DMA requests enabled", "DMA channel 5 enabled for TX",
  "TX and requests disabled", "DMA channel 5 disabled", "codec mute attempted",
  "codec mute confirmed", "peripheral cleanup began"];
const MANUAL_CHECKS = [
  "Confirm the unit, installed build and size proof, SD card, jack state, volume limit and intended route.",
  "Confirm track identity, expected EOF count, auto-advance, mixed-rate changes and return to Home.",
  "Exercise tone edits, volume, physical controls, pause, resume and Stop. Confirm the context of any flat frame intervals.",
  "Verify slot readbacks if installation was part of the run. Record any analog measurements separately.",
];
const START = [0x84, 0x9a, 0x9c, 0x95];
const END = [0x84, 0x9a, 0x9c];
const SIGNATURES = new Map([
  [0x9c, "PWR1"], [0x95, "NTC1"], [0x94, "NTV1"], [0xa1, "PRF1"],
  [0xa5, "PEQ1"], [0x91, "SD01"],
]);
const UINT32_MAX = 0xffffffff;
// Firmware packs uninitialized reserve and deadline metrics into words 4 and 13.
const IDLE_PEQ_WORDS = [0, 0, 0, 0, 0xfff00000, 0, 0, 0, 0, 0, 0, 0, 0, 0x1ffff];
const wordList = (data, offset, length) =>
  Array.from({ length }, (_, i) => data.readUInt32LE(offset + 4 * i));
const zeroFrom = (data, offset) => data.subarray(offset).every(byte => byte === 0);
const profileValue = value => value === UINT32_MAX ? null : value;
const hex = value => "0x" + value.toString(16);
const idle = phase => phase === 0 || phase === 4;

function decodeHealth(data) {
  if (!zeroFrom(data, 21) || data[17] > 1
      || (!data[17] && data.subarray(18, 21).some(Boolean))) {
    throw new Error("invalid health payload");
  }
  const [uptimeMs, inputCount, framebufferRevision] = wordList(data, 4, 3);
  const flags = data[16];
  return {
    uptimeMs, inputCount, framebufferRevision, flags,
    oledHealthy: Boolean(flags & 1),
    audioAvailable: Boolean(flags & 2),
    dacId: data[17] ? data.toString("hex", 18, 21) : null,
  };
}

function decodeCrash(data) {
  if (zeroFrom(data, 4)) return { present: false };
  if (data[7] !== 1) throw new Error("invalid crash record version");
  const [header, cfsr, hfsr, mmfar, bfar, msp, psp, r0, r1, r2, r3, r12, lr, pc, xpsr] =
    wordList(data, 4, 15);
  const panic = Boolean(header & (1 << 9));
  const frameValid = Boolean(header & (1 << 10));
  const mode = (header >>> 12) & 15;
  return {
    present: true, version: data[7], exception: header & 0x1ff, panic,
    mode, modeName: CRASH_MODES[mode] ?? "unknown",
    audioFlags: data[6], audioObservations: CRASH_AUDIO.filter((_, i) => data[6] & (1 << i)),
    cfsr, hfsr, mmfar: cfsr & (1 << 7) ? mmfar : null,
    bfar: cfsr & (1 << 15) ? bfar : null, msp, psp,
    frame: frameValid
      ? { stack: header & (1 << 11) ? "PSP" : "MSP", r0, r1, r2, r3, r12, lr, pc, xpsr }
      : null,
    panicReturnAddress: panic ? pc : null,
  };
}

function decodeTelemetry(data) {
  const [phase, rateHz, frames, total, firstFault, dmaSubmissions, underflows, irq,
    workerStatus, cleanupError, worstInputUs, inputPolls, renderDetail, detail] =
    wordList(data, 8, 14);
  if (phase >= PHASES.length) throw new Error("invalid playback phase");
  return {
    phase, phaseName: PHASES[phase], rateHz, frames, expectedFrames: total || null,
    firstFault, dmaSubmissions, underflows, minFifoWords: irq >>> 24,
    peakRearmTicks: irq & 0xffffff, workerStatus,
    workerState: WORKER_STATES[workerStatus] ?? "unknown",
    cleanupError, worstInputUs, inputPolls, renderDetail, detail,
    dmaFaultDetail: renderDetail & 0xff,
    haltGate: (renderDetail >>> 8) & 0xff,
    timedShutdown: phase === 4 && Boolean(detail & 0x80000000),
    startupIntervalUs: firstFault === 25 ? detail : null,
    codecUpdate: detail & 0x40000000 ? {
      deadlineExpired: Boolean(detail & 0x20000000),
      transfer: (detail >>> 24) & 15,
      originalFault: (detail >>> 16) & 255,
      elapsedUs: detail & 0xffff,
    } : null,
  };
}

function decodePeq(data) {
  const words = wordList(data, 8, 14);
  if (words.every((word, index) => word === IDLE_PEQ_WORDS[index]) || zeroFrom(data, 8)) {
    return null;
  }

  const [rateHz, stagedRevision, publishedRevision, retiredRevision, status, peakSliceTicks,
    peakBlockTicks, peakServiceTicks, peakPollGapUs, peakPublishUs, peakBlockedUs,
    outputClips, internalRails, service] = words;

  const mode = status & 0xff;
  const retiredSections = (status >>> 16) & 0xf;
  if (!rateHz || mode >= PEQ_MODES.length || (status & 0xfe00) || retiredSections > 10 ||
      (retiredSections > 0 && (mode !== 1 || retiredRevision === 0))) {
    throw new Error("invalid PEQ1 payload");
  }

  const minPublished = status >>> 20;
  const minRingAndStaging = service & 0xffff;
  return {
    rateHz, stagedRevision, publishedRevision, retiredRevision,
    mode, modeName: PEQ_MODES[mode], transitioning: Boolean(status & 0x100), retiredSections,
    minPublishedFrames: minPublished === 0xfff ? null : minPublished,
    peakSliceTicks, peakBlockTicks, peakServiceTicks, peakPollGapUs, peakPublishUs, peakBlockedUs,
    outputClips, internalRails,
    minRingAndStagingFrames: minRingAndStaging === 0xffff ? null : minRingAndStaging,
    deadlineMissFlag: Boolean(service & 0x10000),
    underflows: (service >>> 17) & 0x7f, unavailablePublications: service >>> 24,
  };
}

function decode(opcode, data) {
  const signature = SIGNATURES.get(opcode);
  if (signature && data.toString("latin1", 4, 8) !== signature) {
    throw new Error(`expected ${signature} signature`);
  }
  switch (opcode) {
    case 0x84: return decodeHealth(data);
    case 0x9a: return decodeCrash(data);
    case 0x9c:
      if (data[8] >= POWER_STAGES.length || data[9] > 1 || !zeroFrom(data, 10)) {
        throw new Error("invalid PWR1 payload");
      }
      return { stage: data[8], stageName: POWER_STAGES[data[8]], blocked: Boolean(data[9]) };
    case 0x95:
      if (data[8] >= ROUTES.length || data[9] > 1 || !zeroFrom(data, 10)) {
        throw new Error("invalid NTC1 payload");
      }
      return { mode: data[8], name: ROUTES[data[8]], result: data[9] };
    case 0x94: return decodeTelemetry(data);
    case 0xa1: {
      const [worstDecoderUs, worstSdReadUs, minReadyAudioUs, missedDeadlines] =
        wordList(data, 8, 4).map(profileValue);
      return { worstDecoderUs, worstSdReadUs, minReadyAudioUs, missedDeadlines };
    }
    case 0xa5: return decodePeq(data);
    case 0x91: {
      const stacks = { mspBytes: data.readUInt32LE(56), pspBytes: data.readUInt32LE(60) };
      if (data.toString("ascii", 44, 48) === "CAL1") {
        const calBytes = data.readUInt32LE(48);
        if (calBytes === 0 || calBytes > 8192 || calBytes % 4 !== 0) {
          throw new Error("invalid CAL stack watermark");
        }
        stacks.calBytes = calBytes;
      }
      return stacks;
    }
  }
}

function readTrace(traceString, report) {
  const lines = traceString.split(/\r?\n/);
  if (lines.at(-1) === "") lines.pop();
  let begin = 0;
  let end = 0;
  let elapsed = 0;
  let sequence = 1;
  let afterSamples = false;
  let sawPeq = false;
  for (const [index, line] of lines.entries()) {
    try {
      const match = /^([0-9]+) ([0-9a-fA-F]{128})$/.exec(line);
      if (!match) throw new Error("expected decimal milliseconds and 128 hex characters");
      const elapsedMs = Number(match[1]);
      if (!Number.isSafeInteger(elapsedMs)) throw new Error("elapsed milliseconds exceed safe integer range");
      if (elapsedMs < elapsed) throw new Error("elapsed milliseconds decreased");
      elapsed = elapsedMs;
      const data = Buffer.from(match[2], "hex");
      if (data[0] !== 1) throw new Error("expected HID report version 1");
      const opcode = data[1];
      const echoed = data.readUInt16LE(2);
      const atOptionalPosition = begin === START.length && !afterSamples && report.samples.length > 0;
      const skipProfile = atOptionalPosition && (opcode === 0xa5 || opcode === 0xff || opcode === 0x91 || opcode === 0x84)
        && echoed === ((sequence + 1) & 0xffff);
      if (skipProfile) sequence = (sequence + 1) & 0xffff;
      if (echoed !== sequence) throw new Error(`expected sequence ${sequence}, got ${echoed}`);
      sequence = (sequence + 1) & 0xffff;

      let endpoint;
      if (begin < START.length) {
        if (opcode !== START[begin]) throw new Error(`expected opening opcode ${hex(START[begin])}`);
        begin++;
        endpoint = report.before;
      } else if (!afterSamples && opcode === 0x94) {
        report.samples.push({ elapsedMs, sequence: echoed, ...decode(opcode, data) });
        continue;
      } else {
        if (!report.samples.length) throw new Error("expected at least one NTV1 sample");
        afterSamples = true;
        if (skipProfile) report.profileSequenceSkipped = true;
        if (opcode === 0xa1 && end === 0 && !report.metrics && !sawPeq && !report.stacks) {
          report.metrics = { elapsedMs, sequence: echoed, ...decode(opcode, data) };
          continue;
        }
        if ((opcode === 0xa5 || opcode === 0xff) && end === 0 && !sawPeq && !report.stacks) {
          sawPeq = true;
          if (opcode === 0xff) {
            if (!zeroFrom(data, 4)) throw new Error("invalid unsupported PEQ1 reply");
            report.peqAvailability = "unsupported";
          } else {
            const peq = decode(opcode, data);
            report.peqAvailability = peq ? "available" : "no session";
            if (peq) report.peq = { elapsedMs, sequence: echoed, ...peq };
          }
          continue;
        }
        if (opcode === 0x91 && end === 0 && !report.stacks) {
          if (!idle(report.samples.at(-1).phase) && report.samples.at(-1).phase !== 5) throw new Error("SD01 requires an idle or finished NTV1 sample");
          report.stacks = { elapsedMs, sequence: echoed, ...decode(opcode, data) };
          continue;
        }
        if (opcode !== END[end]) {
          throw new Error(end === END.length ? "unexpected report after final PWR1"
            : `expected closing opcode ${hex(END[end])}`);
        }
        end++;
        endpoint = report.after;
      }

      const value = { elapsedMs, sequence: echoed, ...decode(opcode, data) };
      if (opcode === 0x84) endpoint.health = value;
      if (opcode === 0x9a) endpoint.crash = value;
      if (opcode === 0x9c) endpoint.power = value;
      if (opcode === 0x95) report.route = value;
    } catch (error) {
      report.failures.push(`Line ${index + 1}: ${error.message}.`);
      return;
    }
  }
  if (begin < START.length) report.incomplete.push(`Missing opening report ${hex(START[begin])}.`);
  else if (!report.samples.length) report.incomplete.push("Missing NTV1 samples.");
  else if (end < END.length) report.incomplete.push(`Missing closing report ${hex(END[end])}.`);
  else report.traceComplete = true;
}

function checkEndpoints(report) {
  for (const side of ["before", "after"]) {
    const { health, crash, power } = report[side];
    if (health && (!health.oledHealthy || !health.audioAvailable || health.dacId === null)) {
      report.failures.push(`Health ${side} playback lacks OLED health, audio availability or a DAC ID.`);
    }
    if (crash?.present) report.failures.push(`A retained crash record was present ${side} playback.`);
    if (power && (power.stage !== 0 || power.blocked)) {
      report.failures.push(`Power ${side} playback was ${power.stageName}${power.blocked ? " and blocked" : ""}.`);
    }
  }
  const before = report.before.health;
  const after = report.after.health;
  if (before && after) {
    report.uptimeDeltaMs = after.uptimeMs - before.uptimeMs;
    if (report.uptimeDeltaMs < 0) report.failures.push("Device uptime decreased.");
    else if (report.uptimeDeltaMs === 0) report.incomplete.push("Device uptime did not advance.");
    if (before.dacId !== after.dacId || before.flags !== after.flags) {
      report.failures.push("DAC ID or health flags changed.");
    }
  }
  if (report.route?.result === 1) report.failures.push("The route query was denied.");
}

function checkPlayback(report) {
  const { samples, playback } = report;
  let hold = null;
  for (const [index, sample] of samples.entries()) {
    const problems = [
      sample.phase === 5 || sample.phase === 6 ? sample.phaseName : "",
      sample.firstFault ? `first fault ${sample.firstFault}` : "",
      sample.underflows ? `${sample.underflows} DMA underflow(s)` : "",
      sample.cleanupError ? `cleanup error ${sample.cleanupError}` : "",
      sample.renderDetail ? `renderer detail ${hex(sample.renderDetail)}` : "",
      sample.workerStatus >= 4 && sample.workerStatus <= 6 ? `worker ${sample.workerState}` : "",
    ].filter(Boolean);
    if (problems.length) report.failures.push(`NTV1 at ${sample.elapsedMs} ms: ${problems.join(", ")}.`);

    const previous = samples[index - 1];
    const comparable = previous?.phase === 2 && sample.phase === 2 && sample.rateHz > 0
      && previous.rateHz === sample.rateHz && previous.expectedFrames === sample.expectedFrames;
    if (comparable && sample.frames === previous.frames) {
      if (!hold) {
        hold = { fromMs: previous.elapsedMs, toMs: sample.elapsedMs, frames: sample.frames };
        playback.flatIntervals.push(hold);
      }
      hold.toMs = sample.elapsedMs;
    } else {
      hold = null;
      if (comparable && sample.frames > previous.frames) playback.advancingPairs++;
    }
  }
  playback.finalSample = samples.at(-1) ?? null;
  if (!playback.advancingPairs) report.incomplete.push("No comparable playing samples show frame progress.");
  if (!idle(playback.finalSample?.phase)) report.incomplete.push("No idle or finished final playback sample.");
  if (playback.flatIntervals.some(({ fromMs, toMs }) => toMs - fromMs >= 1000)) {
    report.incomplete.push("Frames held for at least one second in playing phase. Confirm a pause or investigate a stall.");
  }
  if (report.metrics?.missedDeadlines > 0) {
    report.failures.push(`PRF1 reports ${report.metrics.missedDeadlines} missed deadline(s).`);
  }
}

/** Analyze a UTF-8 trace already decoded to text. Report values are JSON-safe. */
export function analyze(traceString, expectedPeqSections = null) {
  const report = {
    status: "incomplete",
    traceComplete: false,
    failures: [],
    incomplete: [],
    before: { health: null, crash: null, power: null },
    after: { health: null, crash: null, power: null },
    uptimeDeltaMs: null,
    route: null,
    samples: [],
    playback: { advancingPairs: 0, flatIntervals: [], finalSample: null },
    metrics: null,
    profileSequenceSkipped: false,
    peq: null,
    peqAvailability: "not captured",
    expectedPeqSections,
    stacks: null,
    manualChecks: [...MANUAL_CHECKS],
  };
  readTrace(traceString, report);
  checkEndpoints(report);
  checkPlayback(report);
  if (expectedPeqSections !== null) {
    const { peq, playback } = report;
    if (!peq || peq.rateHz !== playback.finalSample?.rateHz) {
      report.incomplete.push("Missing PEQ1 evidence at the final playback rate.");
    } else if (peq.mode !== 1 || peq.retiredSections !== expectedPeqSections) {
      report.failures.push(
        `Expected ${expectedPeqSections} retired Wet PEQ sections. Observed ${peq.modeName} with ${peq.retiredSections}.`,
      );
    }
  }
  report.status = report.failures.length ? "fail" : report.incomplete.length ? "incomplete" : "pass";
  return report;
}

const available = (value, unit = "") => value === null ? "unavailable" : `${value}${unit}`;
const address = value => value === null ? "unavailable" : hex(value);

function endpointMarkdown({ health, crash, power }) {
  const lines = [];
  lines.push(health
    ? `- Health — uptime ${health.uptimeMs} ms, flags ${hex(health.flags)}, OLED ${health.oledHealthy ? "healthy" : "unhealthy"}, audio ${health.audioAvailable ? "available" : "unavailable"}, DAC ID ${available(health.dacId)}, inputs ${health.inputCount}, framebuffer revision ${health.framebufferRevision}.`
    : "- Health — unavailable.");
  const crashStatus = crash ? (crash.present ? "retained record present" : "empty record") : "unavailable";
  lines.push(`- Crash — ${crashStatus}.`);
  if (crash?.present) {
    lines.push(`  - ${crash.panic ? "Rust panic" : `Exception ${crash.exception}`} in ${crash.modeName}, CFSR ${hex(crash.cfsr)}, HFSR ${hex(crash.hfsr)}, MMFAR ${address(crash.mmfar)}, BFAR ${address(crash.bfar)}.`);
    lines.push(`  - MSP ${hex(crash.msp)}, PSP ${hex(crash.psp)}, audio flags ${hex(crash.audioFlags)}.`);
    if (crash.audioObservations.length) lines.push(`  - Audio observations — ${crash.audioObservations.join(", ")}.`);
    if (crash.panic) lines.push(`  - Panic return address ${hex(crash.panicReturnAddress)}.`);
    if (crash.frame) {
      const { stack, ...registers } = crash.frame;
      const values = Object.entries(registers).map(([reg, value]) => `${reg} ${hex(value)}`);
      lines.push(`  - Exception frame on ${stack} — ${values.join(", ")}.`);
    }
  }
  lines.push(power ? `- Power — ${power.stageName}, ${power.blocked ? "blocked" : "unblocked"}.`
    : "- Power — unavailable.");
  return lines;
}

export function markdown(report) {
  const { status, before, after, route, metrics, peq, stacks, playback } = report;
  const lines = [
    "# Host qualification report", "",
    `**Observed digital checks — ${status}**`, "",
    `Trace framing and report sequence — ${report.traceComplete ? "complete" : "invalid or incomplete"}.`,
  ];
  if (report.failures.length) lines.push("", "## Failures", "", ...report.failures.map(item => `- ${item}`));
  if (report.incomplete.length) lines.push("", "## Incomplete checks", "", ...report.incomplete.map(item => `- ${item}`));
  lines.push("", "## Before playback", "", ...endpointMarkdown(before),
    route ? `- Route — ${route.name} (mode ${route.mode}), query ${route.result ? "denied" : "accepted"}.`
      : "- Route — unavailable.",
    "", "## After playback", "", ...endpointMarkdown(after),
    `- Uptime change — ${available(report.uptimeDeltaMs, " ms")}.`,
    "", "## Playback", "",
    `${report.samples.length} NTV1 sample(s), ${playback.advancingPairs} advancing pair(s) in playing phase.`,
  );
  if (report.samples.length) {
    lines.push("",
      "| Elapsed (ms) | Phase | Rate (Hz) | Frames | Expected | Fault | DMA underflows | Cleanup | Renderer detail |",
      "| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for (const s of report.samples) {
      lines.push(`| ${s.elapsedMs} | ${s.phaseName} | ${s.rateHz} | ${s.frames} | ${s.expectedFrames ?? "unknown"} | ${s.firstFault} | ${s.underflows} | ${s.cleanupError} | ${hex(s.renderDetail)} |`);
    }
    const s = playback.finalSample;
    lines.push("", `Final NTV1 sample — ${s.dmaSubmissions} DMA submissions, minimum FIFO ${s.minFifoWords} words, peak rearm ${s.peakRearmTicks} ticks, worker ${s.workerState} (${s.workerStatus}), longest input transaction ${s.worstInputUs} µs, ${s.inputPolls} input polls.`);
  }
  for (const s of report.samples) {
    const details = [];
    if (s.renderDetail) details.push(`DMA detail ${s.dmaFaultDetail}, halt gate ${HALT_GATES[s.haltGate] ?? s.haltGate}`);
    if (s.startupIntervalUs !== null) details.push(`startup interval ${s.startupIntervalUs} µs`);
    if (s.timedShutdown) details.push("timed shutdown");
    if (s.codecUpdate) {
      const { elapsedUs, transfer, originalFault, deadlineExpired } = s.codecUpdate;
      details.push(`codec update ${elapsedUs} µs, transfer ${transfer}, original fault ${originalFault}, whole-update deadline ${deadlineExpired ? "expired" : "clear"}`);
    } else if (s.detail && s.startupIntervalUs === null && (s.detail & 0x7fffffff)) {
      details.push(`worker or startup detail ${hex(s.detail & 0x7fffffff)}`);
    }
    if (details.length) lines.push("", `- NTV1 at ${s.elapsedMs} ms — ${details.join(", ")}.`);
  }
  if (playback.flatIntervals.length) {
    lines.push("", "Flat intervals in playing phase may be pauses or stalls.", "");
    for (const { fromMs, toMs, frames } of playback.flatIntervals) {
      lines.push(`- ${fromMs}–${toMs} ms (${toMs - fromMs} ms) at frame ${frames}.`);
    }
  }
  lines.push("", "## Timing and stack", "");
  if (metrics) {
    lines.push(
      `- Worst decoder — ${available(metrics.worstDecoderUs, " µs")}.`,
      `- Worst SD read — ${available(metrics.worstSdReadUs, " µs")}.`,
      `- Minimum ready audio — ${available(metrics.minReadyAudioUs, " µs")}.`,
      `- Missed deadlines — ${available(metrics.missedDeadlines)}.`,
    );
  } else {
    lines.push(report.profileSequenceSkipped
      ? "- PRF1 — unavailable (one skipped request)."
      : "- PRF1 — unavailable.");
  }
  if (peq) {
    lines.push(
      `- PEQ1 — retired ${peq.modeName}, ${peq.retiredSections} active sections at ${peq.rateHz} Hz. Ramp ${peq.transitioning ? "in progress" : "settled"}.`,
      `- PEQ revisions — staged ${peq.stagedRevision}, published ${peq.publishedRevision}, retired ${peq.retiredRevision}.`,
      `- PEQ timing — peaks of ${peq.peakSliceTicks} DSP slice, ${peq.peakBlockTicks} DSP block, ${peq.peakServiceTicks} renderer service (48 MHz ticks).`,
      `- PEQ publication — peak poll gap ${peq.peakPollGapUs} µs, publish delay ${peq.peakPublishUs} µs, blocked time ${peq.peakBlockedUs} µs.`,
      `- PEQ reserve — minimum published ${available(peq.minPublishedFrames, " frames")}, minimum ring plus staging ${available(peq.minRingAndStagingFrames, " frames")}.`,
      `- PEQ events — ${peq.outputClips} output clips, ${peq.internalRails} internal rails, ${peq.deadlineMissFlag ? "set" : "clear"} deadline miss flag, ${peq.underflows} underflows, ${peq.unavailablePublications} unavailable publications.`,
    );
  } else {
    lines.push(`- PEQ1 — unavailable (${report.peqAvailability}).`);
  }
  if (report.expectedPeqSections !== null) {
    lines.push(`- Required retired Wet PEQ sections — ${report.expectedPeqSections}.`);
  }
  if (stacks) {
    const cal = stacks.calBytes === undefined ? "" : `, CAL ${stacks.calBytes} B`;
    lines.push(`- SD01 stack watermarks — MSP ${stacks.mspBytes} B, PSP ${stacks.pspBytes} B${cal}.`);
  } else {
    lines.push("- SD01 stack watermarks — unavailable.");
  }
  lines.push("", "## Manual checks", "", ...report.manualChecks.map(item => `- [ ] ${item}`), "");
  return lines.join("\n");
}
