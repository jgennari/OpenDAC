import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const seconds = 30;
const startLimitMs = 1_500;
const controlLimitMs = 250;
// The guest's Back input is a 575 ms wheel hold.
const stopLimitMs = 575 + controlLimitMs;
// The guest starts at low codec volume. This still requires several 16-bit
// PCM steps after the browser sink's 1/4 gain, well above silence.
const audible = 0.00002;
const silence = 1e-7;

function waveform(rate, frequencies) {
    const pcm = Buffer.alloc(44 + seconds * rate * 4);
    pcm.write('RIFF');
    pcm.writeUInt32LE(pcm.length - 8, 4);
    pcm.write('WAVEfmt ', 8);
    pcm.writeUInt32LE(16, 16);
    pcm.writeUInt16LE(1, 20);
    pcm.writeUInt16LE(2, 22);
    pcm.writeUInt32LE(rate, 24);
    pcm.writeUInt32LE(rate * 4, 28);
    pcm.writeUInt16LE(4, 32);
    pcm.writeUInt16LE(16, 34);
    pcm.write('data', 36);
    pcm.writeUInt32LE(pcm.length - 44, 40);
    for (let frame = 0; frame < seconds * rate; frame++) {
        for (let channel = 0; channel < 2; channel++) {
            const phase = 2 * Math.PI * frame * frequencies[channel] / rate;
            pcm.writeInt16LE(Math.round(24_000 * Math.sin(phase)), 44 + frame * 4 + channel * 2);
        }
    }
    return pcm;
}

export function audioFixtures(directory) {
    const wavHz = [440, 733];
    const flacHz = [541, 907];
    const wav = join(directory, 'smoke.wav');
    const source = join(directory, 'smoke-flac-source.wav');
    const flac = join(directory, 'smoke.flac');
    writeFileSync(wav, waveform(48_000, wavHz));
    writeFileSync(source, waveform(96_000, flacHz));
    execFileSync('flac', ['--silent', '--no-padding', '-o', flac, source]);
    return [
        { name: 'smoke.wav', file: wav, hz: wavHz },
        { name: 'smoke.flac', file: flac, hz: flacHz },
    ];
}

export async function installCapture(page, moduleURL) {
    await page.addInitScript((url) => {
        const monitor = window.nanoSmokeAudio = { contexts: [], inputs: {}, errors: [] };
        for (const event of ['keydown', 'blur']) {
            window.addEventListener(event, (input) => {
                if (input.isTrusted && input.target.id === 'echolab') {
                    monitor.inputs[input.code ?? event] = {
                        wall: performance.now(),
                        time: monitor.contexts.at(-1)?.context.currentTime,
                    };
                }
            }, true);
        }

        const connect = AudioNode.prototype.connect;
        const disconnect = AudioNode.prototype.disconnect;
        const mixFor = new WeakMap();
        AudioNode.prototype.connect = function (target, ...ports) {
            const mix = mixFor.get(target);
            if (mix) {
                connect.call(this, mix, ...ports);
                return target;
            }
            return connect.call(this, target, ...ports);
        };
        AudioNode.prototype.disconnect = function (...args) {
            if (mixFor.has(args[0])) args[0] = mixFor.get(args[0]);
            return disconnect.apply(this, args);
        };

        const start = AudioBufferSourceNode.prototype.start;
        AudioBufferSourceNode.prototype.start = function (when = 0, offset = 0, duration) {
            const state = monitor.contexts.find(({ context }) => context === this.context);
            if (state && this.buffer && !hasMeasuredSource(state)) {
                for (let channel = 0; channel < this.buffer.numberOfChannels; channel++) {
                    for (const value of this.buffer.getChannelData(channel)) {
                        state.sourcePeak = Math.max(state.sourcePeak ?? 0, Math.abs(value));
                    }
                }
            }
            const result = start.apply(this, arguments);
            if (state && this.buffer) {
                const now = this.context.currentTime;
                const begin = Math.max(now, when);
                state.queue.push([now, begin,
                    begin + Math.min(this.buffer.duration - offset, duration ?? Infinity)
                        / this.playbackRate.value]);
            }
            return result;
        };

        function hasMeasuredSource(state) {
            return (state.sourcePeak ?? 0) > 0;
        }

        window.AudioContext = new Proxy(AudioContext, {
            construct(target, args) {
                const context = new target(...args);
                const mix = context.createGain();
                const destination = context.destination;
                mix.channelCount = destination.channelCount;
                mix.channelCountMode = 'explicit';
                connect.call(mix, destination);
                mixFor.set(destination, mix);
                const state = { context, rows: [], queue: [] };
                monitor.contexts.push(state);
                context.audioWorklet.addModule(url).then(() => {
                    const tap = new AudioWorkletNode(context, 'nano-smoke-capture', {
                        channelCount: 2, channelCountMode: 'explicit', outputChannelCount: [2],
                    });
                    tap.port.onmessage = ({ data }) => {
                        const wall = performance.now();
                        for (const row of data) {
                            state.outputPeak = Math.max(state.outputPeak ?? 0, row[2], row[4]);
                            state.rows.push([...row, wall]);
                        }
                    };
                    tap.onprocessorerror = () => monitor.errors.push('Capture processor stopped');
                    connect.call(mix, tap);
                    connect.call(tap, destination);
                }).catch((error) => monitor.errors.push(String(error)));
                return context;
            },
        });
    }, moduleURL);
}

function snapshot(page, detail = 'tail') {
    return page.evaluate((detail) => {
        const { contexts, inputs, errors } = window.nanoSmokeAudio;
        const state = contexts.at(-1);
        return {
            errors, inputs, wall: performance.now(),
            state: state?.context.state,
            scheduled: state?.queue.length ?? 0,
            sourcePeak: state?.sourcePeak, outputPeak: state?.outputPeak,
            rate: state?.context.sampleRate, time: state?.context.currentTime,
            rows: state?.rows.slice(detail === 'all' ? 0 : -512) ?? [],
            queue: detail === 'all' ? state?.queue ?? [] : [],
        };
    }, detail);
}

function sampleAfter(capture, mark) {
    return capture.rows.filter(([frame, , , , , , , , , wall]) =>
        mark.time === undefined ? wall >= mark.wall : frame >= mark.time * capture.rate);
}

function hasSignal(row) {
    return row[2] > audible || row[4] > audible;
}

async function startTrack(page, waitFor) {
    const baseline = await snapshot(page);
    await page.keyboard.press('Space');
    let capture;
    try {
        return await waitFor('rendered audio after Play', async () => {
            capture = await snapshot(page);
            assert.deepEqual(capture.errors, []);
            const mark = capture.inputs.Space;
            if (!mark || mark.wall < baseline.wall) return false;
            const signal = sampleAfter(capture, mark).find(hasSignal);
            if (!signal) return false;
            return { mark, startMs: signal[9] - mark.wall };
        });
    } catch (error) {
        const trustedPlay = capture?.inputs.Space?.wall >= baseline.wall;
        throw new Error(`${error.message} Chrome audio context: ${capture?.state ?? 'absent'}, `
            + `scheduled buffers: ${capture?.scheduled ?? 0}, trusted Play: ${trustedPlay}, `
            + `source peak: ${capture?.sourcePeak ?? 'unobserved'}, output peak: ${capture?.outputPeak ?? 'unobserved'}.`,
            { cause: error });
    }
}

function measure(capture, mark) {
    const rows = sampleAfter(capture, mark);
    const first = rows.findIndex(hasSignal);
    const last = rows.findLastIndex(hasSignal);
    assert.ok(first >= 0 && last > first, 'No sustained signal reached the Chrome destination');
    const active = rows.slice(first, last + 1);
    const rate = capture.rate;
    let gap = 0;
    let maxGap = 0;
    let underruns = 0;
    let missing = 0;
    let expectedFrame = active[0][0];
    let heard = 0;
    const crossings = [0, 0];
    let expectedRendered = active[0][8];
    let repeatedTimestamps = 0;
    for (const [index, row] of active.entries()) {
        const [frame, count, left, leftCrossings, right, rightCrossings, , , rendered] = row;
        // Count actual samples in the worklet before postMessage. Chromium
        // sometimes reports the previous quantum's currentFrame twice and
        // catches up on the very next callback. Require both neighbors and
        // uninterrupted sample counts before treating this as clock jitter.
        missing += Math.abs(rendered - expectedRendered);
        expectedRendered = rendered + count;
        if (index > 0 && frame === expectedFrame - count
            && frame === active[index - 1][0] && active[index + 1]?.[0] === expectedFrame + count) {
            repeatedTimestamps++;
        } else {
            missing += Math.abs(frame - expectedFrame);
        }
        expectedFrame += count;
        if (left > audible && right > audible) {
            heard += count;
            gap = 0;
        } else {
            if (gap === 0) underruns++;
            gap += count;
            maxGap = Math.max(maxGap, gap);
        }
        crossings[0] += leftCrossings;
        crossings[1] += rightCrossings;
    }
    const begin = active[0][0] / rate;
    const end = expectedFrame / rate;
    const scheduled = capture.queue.filter(([, start]) => start > begin && start < end);
    const longestZero = active.slice(1, -1)
        .reduce((longest, row) => Math.max(longest, row[6], row[7]), 0);
    // Multiple buffer sources can be submitted on one JS turn. Measure reserve before new
    // submissions and distinguish it from the lead after the submission.
    let queueGaps = 0;
    let minReserve = Infinity;
    let priorEnd = capture.queue.find(([, start, stop]) => start <= begin && begin < stop)?.[2];
    for (const [now, start, stop] of scheduled) {
        if (priorEnd !== undefined) {
            minReserve = Math.min(minReserve, priorEnd - now);
            if (start - priorEnd > 1 / rate) queueGaps++;
        }
        priorEnd = stop;
    }
    return {
        pitchHz: crossings.map((count) => count / (heard / rate)),
        signalSeconds: heard / rate,
        audioClockSeconds: end - begin,
        wallSeconds: (active.at(-1)[9] - active[0][9]) / 1000,
        maxGapMs: maxGap * 1000 / rate,
        maxZeroMs: longestZero * 1000 / rate,
        outputUnderruns: underruns,
        missingCaptureFrames: missing,
        repeatedTimestamps,
        scheduledBuffers: scheduled.length,
        queueGaps,
        minReserveMs: Number.isFinite(minReserve) ? minReserve * 1000 : null,
    };
}

async function quietAfter(page, waitFor, mark, label) {
    assert.ok(mark && Number.isFinite(mark.time), `${label}: lacked a trusted input event on active Web Audio`);
    await waitFor(`${label} capture window`, async () => {
        const current = await snapshot(page);
        assert.deepEqual(current.errors, []);
        return (current.rows.at(-1)?.[0] / current.rate - mark.time >= 0.8) && current;
    });
    const capture = await snapshot(page, 'all');
    const samples = sampleAfter(capture, mark);
    assert.ok(samples.length > 0 && samples[0][0] / capture.rate - mark.time <= 0.005,
        `${label} capture did not cover the input boundary`);
    const noisy = samples.filter((row) => Math.max(row[2], row[4]) > silence);
    const lastNoisy = noisy.at(-1);
    const muteMs = lastNoisy ? ((lastNoisy[0] + lastNoisy[1]) / capture.rate - mark.time) * 1000 : 0;
    console.log(`Nano audio ${label}: last nonsilent sample within ${muteMs.toFixed(1)} ms`);
    return muteMs;
}

export async function verifyAudio(page, fixtures, { home, waitFor, stableOled, readOled, select }) {
    const canvas = page.locator('#echolab');
    const restart = page.locator('#firmware-restart');
    const failures = [];
    const volumePixels = (frame) => frame && Array.from({ length: 7 }, (_, row) => {
        const start = (row + 8) * 128 + 89;
        return frame.slice(start, start + 27);
    }).join('');

    async function openTrack(startupMark) {
        await stableOled('Home after virtual SD boot', (frame) => frame === home);
        await canvas.focus();
        let last = home;
        for (const label of ['Player', 'Folders', 'SD track list']) {
            await select();
            const prior = last;
            last = await stableOled(label, (frame) => frame !== prior);
        }
        const idle = await snapshot(page, 'all');
        assert.deepEqual(idle.errors, []);
        const idleRows = sampleAfter(idle, startupMark);
        assert.ok(idleRows.every((row) => Math.max(row[2], row[4]) <= silence), 'Audible startup before Play');
        return last;
    }

    for (const { hz, file, name } of fixtures) {
        for (const check of ['EOF', 'Stop and focus loss']) {
            try {
                await page.evaluate(() => {
                    const state = window.nanoSmokeAudio.contexts.at(-1);
                    if (state) {
                        state.rows.length = 0;
                        state.queue.length = 0;
                        state.sourcePeak = 0;
                        state.outputPeak = 0;
                    }
                });
                await page.locator('#nano-sd-files').setInputFiles(file);
                await waitFor(`mount ${name}`, async () => {
                    const error = (await page.locator('#nano-sd-file-error').textContent())
                        || (await page.locator('#nano-sd-error').textContent());
                    assert.equal(error, '');
                    return await canvas.getAttribute('data-nano-sd-count') === '1'
                        && await page.locator('#nano-sd-import').isEnabled();
                });
                const listing = await openTrack(await snapshot(page));
                const start = await startTrack(page, waitFor);
                console.log(`Nano audio ${name} ${check}: Play to captured signal ${start.startMs.toFixed(1)} ms`);

                if (check === 'EOF') {
                    let eofError;
                    try {
                        await waitFor(`${name} natural EOF`, async () => {
                            const current = await snapshot(page);
                            const last = sampleAfter(current, start.mark).findLast(hasSignal);
                            if (last && current.rows.at(-1)[0] - last[0] < current.rate / 4) return false;
                            return await readOled() === listing;
                        });
                    } catch (error) {
                        eofError = error;
                    }
                    const metrics = measure(await snapshot(page, 'all'), start.mark);
                    console.log(`Nano audio ${name} ${JSON.stringify(metrics)}`);
                    if (eofError) throw eofError;
                    assert.ok(start.startMs <= startLimitMs, 'Play to audio exceeded 1.5 s');
                    for (const [channel, expected] of hz.entries()) {
                        assert.ok(Math.abs(metrics.pitchHz[channel] - expected) <= 2,
                            `Channel ${channel} pitch ${metrics.pitchHz[channel]} Hz, expected ${expected} Hz`);
                    }
                    assert.ok(Math.abs(metrics.signalSeconds - seconds) <= 0.10, 'Rendered signal duration out of tolerance');
                    assert.ok(Math.abs(metrics.audioClockSeconds - seconds) <= 0.10, 'Audio clock duration out of tolerance');
                    assert.ok(Math.abs(metrics.wallSeconds - seconds) <= 0.25, 'Playback did not sustain wall-clock real time');
                    assert.equal(metrics.outputUnderruns, 0, 'Audio destination underruns');
                    assert.ok(metrics.maxZeroMs <= 1, 'Sub-quantum audio destination dropout');
                    assert.equal(metrics.missingCaptureFrames, 0, 'Chrome capture discontinuity');
                    assert.equal(metrics.queueGaps, 0, 'Web Audio source queue underruns');
                    if (metrics.scheduledBuffers > 0) assert.ok(metrics.minReserveMs > 0, 'Audio source queue ran dry');
                } else {
                    const beforeVolume = volumePixels(await readOled());
                    assert.ok(beforeVolume, 'No Now Playing OLED during audible playback');
                    await page.keyboard.press('ArrowUp');
                    const volumeChanged = await waitFor('volume changes while playing', async () => {
                        const pixels = volumePixels(await readOled());
                        return pixels && pixels !== beforeVolume && pixels.includes('1') && snapshot(page);
                    }, { interval: 12 });
                    const volumeMark = volumeChanged.inputs.ArrowUp;
                    assert.ok(volumeMark?.wall >= start.mark.wall, 'Volume control did not receive a trusted keydown');
                    const volumeMs = volumeChanged.wall - volumeMark.wall;
                    console.log(`Nano audio ${name}: volume OLED response ${volumeMs.toFixed(1)} ms`);
                    await page.keyboard.press('Escape');
                    const stopMark = (await snapshot(page)).inputs.Escape;
                    let stopMs = Infinity;
                    let stopMuteMs = Infinity;
                    try {
                        const stopped = await waitFor('Stop returned to the track list', async () =>
                            await readOled() === listing && snapshot(page), { interval: 12 });
                        stopMs = stopped.wall - stopMark?.wall;
                    } catch (error) {
                        failures.push(`${name} Stop OLED: ${error.message}`);
                        console.error(failures.at(-1));
                    }
                    console.log(`Nano audio ${name}: Stop OLED response ${stopMs.toFixed(1)} ms`);
                    try {
                        stopMuteMs = await quietAfter(page, waitFor, stopMark, 'Stop');
                    } catch (error) {
                        failures.push(`${name} Stop audio: ${error.message}`);
                        console.error(failures.at(-1));
                    }
                    if (!Number.isFinite(stopMs) || !Number.isFinite(stopMuteMs)) {
                        await restart.click();
                        await openTrack(await snapshot(page));
                    }

                    const replay = await startTrack(page, waitFor);
                    // Move actual keyboard focus away from the Nano canvas via the browser.
                    await page.locator('#firmware-restart').focus();
                    const blurred = await snapshot(page);
                    assert.ok(blurred.inputs.blur?.wall >= replay.mark.wall, 'Nano canvas did not receive a trusted blur');
                    const blurMuteMs = await quietAfter(page, waitFor, blurred.inputs.blur, 'focus loss');
                    await canvas.focus();
                    const refocusMs = await quietAfter(page, waitFor, (await snapshot(page)), 'refocus without Play');

                    await restart.click();
                    await openTrack(await snapshot(page));
                    const restarted = await startTrack(page, waitFor);
                    await page.keyboard.press('Escape');
                    await stableOled('Stop after firmware restart', (frame) => frame === listing);
                    const restartMuteMs = await quietAfter(page, waitFor, (await snapshot(page)).inputs.Escape, 'Stop after restart');

                    const lateControls = [];
                    if (volumeMs > controlLimitMs) lateControls.push('volume OLED response');
                    if (stopMark?.wall < start.mark.wall || stopMs > stopLimitMs) lateControls.push('Stop OLED response');
                    if (stopMuteMs > stopLimitMs || restartMuteMs > stopLimitMs) lateControls.push('Stop audio cutoff');
                    if (blurMuteMs > controlLimitMs) lateControls.push('focus-loss audio cutoff');
                    if (refocusMs > 0) lateControls.push('audio on refocus without Play');
                    if (restarted.startMs > startLimitMs) lateControls.push('Play after firmware restart');
                    assert.deepEqual(lateControls, [], 'Controls exceeded their timing or silence limits');
                }
                console.log(`PASS: ${name} ${check}`);
            } catch (error) {
                failures.push(`${name} ${check}: ${error.stack ?? error}`);
                console.error(failures.at(-1));
            }
        }
    }
    await page.locator('#nano-sd-clear').click();
    await waitFor('clear virtual SD', async () => await canvas.getAttribute('data-nano-sd-count') === '0');
    return failures;
}
