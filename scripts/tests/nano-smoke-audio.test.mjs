import assert from 'node:assert/strict';
import { test } from 'node:test';
import { measure } from '../nano-smoke-audio.mjs';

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
