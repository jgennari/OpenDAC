import assert from 'node:assert/strict';
import { test } from 'node:test';
import { measure, verifyTrackMetrics } from '../nano-smoke-audio.mjs';

function capture(queue) {
    // Three contiguous rendered windows, beginning one second into the context.
    const rows = [1000, 1100, 1200].map((frame) =>
        [frame, 100, 1, 44, 1, 73, 0, 0, frame, frame]);
    return measure({ rows, rate: 1000, queue }, { time: 1 });
}

test('reports minimum lead before a submission and allows contiguous buffers', () => {
    const result = capture([[0.9, 1, 1.1], [1.08, 1.1, 1.2], [1.08, 1.2, 1.3]]);
    assert.equal(result.queueGaps, 0);
    assert.equal(result.firstGapSeconds, null);
    assert.equal(Math.round(result.minReserveMs), 20);
    assert.equal(Math.round(result.minimumAtSeconds * 1000), 80);
});

test('locates first gap and worst late submission independently of captured signal', () => {
    const result = capture([[0.9, 1, 1.1], [1.11, 1.11, 1.2], [1.24, 1.24, 1.3]]);
    assert.equal(result.outputUnderruns, 0);
    assert.equal(result.queueGaps, 2);
    assert.equal(Math.round(result.firstGapSeconds * 1000), 100);
    assert.equal(Math.round(result.minReserveMs), -40);
    assert.equal(Math.round(result.minimumAtSeconds * 1000), 240);
});

const flacPitch = [541, 907];
const continuous = {
    pitchHz: flacPitch,
    signalSeconds: 30,
    audioClockSeconds: 30,
    wallSeconds: 30,
    outputUnderruns: 0,
    maxZeroMs: 0.0625,
    missingCaptureFrames: 0,
    clockDriftFrames: 0,
    scheduledBuffers: 1166,
    queueGaps: 0,
    minReserveMs: 45,
};

test('reports the FLAC destination underruns from CI before the biased pitch estimate', () => {
    const signalSeconds = 30.074666666666666;
    const metrics = {
        ...continuous,
        pitchHz: [16_229, 27_210].map((count) => count / signalSeconds),
        signalSeconds,
        audioClockSeconds: 33.53066666666666,
        wallSeconds: 33.5012,
        outputUnderruns: 23,
        maxZeroMs: 187.97916666666666,
        queueGaps: 23,
        minReserveMs: -177.9791666666739,
    };
    assert.ok(flacPitch[1] - metrics.pitchHz[1] > 2);
    assert.throws(() => verifyTrackMetrics(metrics, flacPitch), /Audio destination underruns/);
});

test('keeps the pitch and source continuity checks on a complete destination capture', () => {
    verifyTrackMetrics(continuous, flacPitch);
    assert.throws(() => verifyTrackMetrics({ ...continuous, pitchHz: [541, 904.75] }, flacPitch),
        /Channel 1 pitch/);
    assert.throws(() => verifyTrackMetrics({ ...continuous, queueGaps: 1 }, flacPitch),
        /Web Audio source queue underruns/);
});
