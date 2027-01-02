import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const seconds = 30;
const startLimitMs = 1_500;
const controlLimitMs = 250;
// Unmodified hardware firmware refreshes the OLED at burst = 1 (1 byte/ms,
// 556 bytes per frame), so a volume update can wait up to two refreshes
// (~1.1 s) when one is already in flight, plus browser capture latency.
const volumeOledLimitMs = 1_500;
// Play fires on release after a 25 ms GPIO press and 10 ms debounce.
// Allow for the 225 ms scheduled queue and one worker/audio update.
const pauseLimitMs = 225 + 25 + 10 + 40;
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
                if (input.isTrusted && input.target.id === 'opendac') {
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

// Measure active emulator time between the first and last PCM deliveries.
// Include ticks producing no output, exclude waits for Web Audio credit.
async function profilePlayback(page) {
    const worker = page.workers().find((entry) => entry.url().endsWith('/nano-worker.js'));
    assert.ok(worker, 'Missing Nano worker');
    await worker.evaluate(async () => {
        const { NanoWorker } = await import(new URL('./pkg/opendac_sim.js', self.location.href).href);
        const tick = NanoWorker.prototype.tick;
        const post = self.postMessage;
        let busyMs = 0;
        let producedSeconds = 0;
        let lastDelivery;
        let maxDeliveryMs = 0;
        let activeSeconds = 0;
        self.postMessage = function (message, ...args) {
            if (message[0] === 'pcm') {
                const now = performance.now();
                if (lastDelivery !== undefined) {
                    maxDeliveryMs = Math.max(maxDeliveryMs, now - lastDelivery);
                }
                lastDelivery = now;
                for (const [rate, pcm] of message[3]) producedSeconds += pcm.length / (2 * rate);
            }
            return post.call(this, message, ...args);
        };
        NanoWorker.prototype.tick = function () {
            const before = producedSeconds;
            const start = performance.now();
            const result = tick.call(this);
            if (producedSeconds > 0) busyMs += performance.now() - start;
            if (producedSeconds > before) activeSeconds = busyMs / 1000;
            return result;
        };
        self.stopProfile = () => {
            NanoWorker.prototype.tick = tick;
            self.postMessage = post;
            delete self.stopProfile;
            return { producedSeconds, activeSeconds, maxDeliveryMs };
        };
    });
    return () => worker.evaluate(() => self.stopProfile());
}

export function measure(capture, mark) {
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
    let maxClockSkewFrames = 0;
    for (const row of active) {
        const [frame, count, left, leftCrossings, right, rightCrossings, , , rendered] = row;
        // The worklet numbers each rendered sample before postMessage.
        // Count dropped or duplicated samples independently of currentFrame,
        // which can briefly repeat and catch up across several callbacks.
        missing += Math.abs(rendered - expectedRendered);
        expectedRendered = rendered + count;
        maxClockSkewFrames = Math.max(maxClockSkewFrames, Math.abs(frame - expectedFrame));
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
    const endFrame = active.at(-1)[0] + active.at(-1)[1];
    const end = endFrame / rate;
    const scheduled = capture.queue.filter(([, start]) => start > begin && start < end);
    const longestZero = active.slice(1, -1)
        .reduce((longest, row) => Math.max(longest, row[6], row[7]), 0);
    // Multiple buffer sources can be submitted on one JS turn. Measure reserve before new
    // submissions and distinguish it from the lead after the submission.
    let queueGaps = 0;
    let minReserve = Infinity;
    let minimumAtSeconds = null;
    let firstGapSeconds = null;
    let priorEnd = capture.queue.find(([, start, stop]) => start <= begin && begin < stop)?.[2];
    for (const [now, start, stop] of scheduled) {
        if (priorEnd !== undefined) {
            if (priorEnd - now < minReserve) {
                minReserve = priorEnd - now;
                minimumAtSeconds = now - begin;
            }
            if (start - priorEnd > 1 / rate) {
                firstGapSeconds ??= priorEnd - begin;
                queueGaps++;
            }
        }
        priorEnd = stop;
    }
    return {
        crossings,
        // A block that straddles a dropout can contribute its full frame count
        // with only a few crossings. Pitch is meaningful after continuity passes.
        pitchHz: crossings.map((count) => count / (heard / rate)),
        signalSeconds: heard / rate,
        audioClockSeconds: end - begin,
        wallSeconds: (active.at(-1)[9] - active[0][9]) / 1000,
        maxGapMs: maxGap * 1000 / rate,
        maxZeroMs: longestZero * 1000 / rate,
        outputUnderruns: underruns,
        missingCaptureFrames: missing,
        maxClockSkewFrames,
        clockDriftFrames: endFrame - expectedFrame,
        scheduledBuffers: scheduled.length,
        queueGaps,
        firstGapSeconds,
        minimumAtSeconds,
        minReserveMs: Number.isFinite(minReserve) ? minReserve * 1000 : null,
    };
}

export function verifyTrackMetrics(metrics, hz) {
    assert.equal(metrics.missingCaptureFrames, 0, 'Chrome capture discontinuity');
    assert.equal(metrics.clockDriftFrames, 0, 'Audio clock and rendered sample count diverged');
    assert.equal(metrics.outputUnderruns, 0, 'Audio destination underruns');
    assert.ok(metrics.maxZeroMs <= 1, 'Sub-quantum audio destination dropout');
    assert.equal(metrics.queueGaps, 0, 'Web Audio source queue underruns');
    if (metrics.scheduledBuffers > 0) assert.ok(metrics.minReserveMs > 0, 'Audio source queue ran dry');
    for (const [channel, expected] of hz.entries()) {
        assert.ok(Math.abs(metrics.pitchHz[channel] - expected) <= 2,
            `Channel ${channel} pitch ${metrics.pitchHz[channel]} Hz, expected ${expected} Hz`);
    }
    assert.ok(Math.abs(metrics.signalSeconds - seconds) <= 0.10, 'Rendered signal duration out of tolerance');
    assert.ok(Math.abs(metrics.audioClockSeconds - seconds) <= 0.10, 'Audio clock duration out of tolerance');
    assert.ok(Math.abs(metrics.wallSeconds - seconds) <= 0.25, 'Playback did not sustain wall-clock real time');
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

export async function verifyLiveTone(page, { waitFor, stableOled, select, tools }) {
    // Reuse the destination worklet. Match a sustained tail of rendered audio so
    // initial codec fades and previously queued PCM can drain before each check.
    async function waitForAudio(label, mark, hz) {
        let observed = 'waiting for captured samples';
        try {
            await waitFor(label, async () => {
                const capture = await snapshot(page);
                assert.deepEqual(capture.errors, []);
                const rows = sampleAfter(capture, mark);
                const last = rows.at(-1);
                if (!last) return false;
                const end = last[8] + last[1];
                const tail = rows.filter((row) => row[8] >= end - capture.rate / 4);
                const frames = tail.reduce((total, row) => total + row[1], 0);
                if (frames < capture.rate / 5 || frames !== end - tail[0][8]) return false;
                if (hz === 0) {
                    const peak = Math.max(...tail.map((row) => Math.max(row[2], row[4])));
                    observed = `peak ${peak}`;
                    return peak <= silence;
                }
                const pitch = [3, 5].map((column) =>
                    tail.reduce((total, row) => total + row[column], 0) * capture.rate / frames);
                observed = `pitch ${pitch.map((value) => value.toFixed(1)).join(' / ')} Hz`;
                return pitch.every((value) => Math.abs(value - hz) <= 12)
                    && tail.every((row) => row[2] > audible && row[4] > audible);
            });
        } catch (error) {
            throw new Error(`${error.message}. Web Audio: ${observed}.`, { cause: error });
        }
        console.log(`PASS: ${label} (${observed})`);
    }

    async function press(key) {
        const before = await snapshot(page);
        await page.keyboard.press(key);
        const mark = (await snapshot(page)).inputs[key];
        assert.ok(mark?.wall >= before.wall, `Live Sine Tone did not receive trusted ${key}`);
        return mark;
    }

    await select();
    const idle = await stableOled('Sine Tone setup', (frame) => frame !== tools);
    const start = await press('Space');
    const playing = await stableOled('Live Sine Tone editor', (frame) => frame !== idle);
    await waitForAudio('Live Sine Tone at 440 Hz', start, 440);

    await select();
    const coarse = await stableOled('Live Sine Tone 100 Hz step', (frame) => frame !== playing);
    const retune = await press('ArrowDown');
    const tuned = await stableOled('Retuned Sine Tone', (frame) => frame !== coarse);
    await waitForAudio('Live Sine Tone retuned to 540 Hz', retune, 540);

    const pause = await press('Space');
    const paused = await stableOled('Paused Sine Tone', (frame) => frame !== tuned);
    await waitForAudio('Live Sine Tone paused', pause, 0);

    const resume = await press('Space');
    const resumed = await stableOled('Resumed Sine Tone', (frame) => frame !== paused);
    await waitForAudio('Live Sine Tone resumed at 540 Hz', resume, 540);

    const stop = await press('Escape');
    await stableOled('Sine Tone editor closed', (frame) => frame !== resumed);
    await waitForAudio('Live Sine Tone stopped', stop, 0);
}

export async function verifyAudio(page, fixtures, { home, waitFor, stableOled, readOled, select }) {
    const canvas = page.locator('#opendac');
    const restart = page.locator('#firmware-restart');
    const failures = [];
    const volumePixels = (frame) => frame && Array.from({ length: 7 }, (_, row) => {
        const start = (row + 9) * 128 + 2;
        return frame.slice(start, start + 27);
    }).join('');

    async function openTrack(startupMark) {
        await stableOled('Home after virtual SD boot', (frame) => frame === home);
        await canvas.focus();
        let last = home;
        for (const label of ['Player', 'SD track list']) {
            await select();
            const prior = last;
            last = await stableOled(label, (frame) => frame !== prior);
        }
        // The first discovered entry can precede end-of-directory. Require
        // the inset focus band and the slash in 01/01 before saving the reference.
        last = await stableOled('complete single-track list', (frame) =>
            frame.slice(7 * 128, 8 * 128) === '0' + '1'.repeat(126) + '0'
            && frame[116] === '1' && frame[4 * 128 + 113] === '1');
        const idle = await snapshot(page, 'all');
        assert.deepEqual(idle.errors, []);
        const idleRows = sampleAfter(idle, startupMark);
        assert.ok(idleRows.every((row) => Math.max(row[2], row[4]) <= silence), 'Audible startup before Play');
        return last;
    }

    for (const { hz, file, name } of fixtures) {
        for (const check of ['EOF', 'Wheel pause, Back and focus loss']) {
            let profile;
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
                profile = check === 'EOF' && await profilePlayback(page);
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
                    const timing = await profile();
                    profile = undefined;
                    Object.assign(metrics, timing, { realtimeFactor: timing.producedSeconds / timing.activeSeconds });
                    console.log(`Nano audio ${name} ${JSON.stringify(metrics)}`);
                    if (eofError) throw eofError;
                    assert.ok(timing.activeSeconds > 0 && timing.producedSeconds >= seconds - 0.1,
                        'Incomplete Nano worker playback profile');
                    assert.ok(start.startMs <= startLimitMs, 'Play to audio exceeded 1.5 s');
                    verifyTrackMetrics(metrics, hz);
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
                    await select();
                    const click = (await snapshot(page)).inputs.Enter;
                    const clickMuteMs = await quietAfter(page, waitFor, click, 'Wheel pause');
                    assert.ok(click.wall >= start.mark.wall && clickMuteMs <= pauseLimitMs,
                        'Wheel click did not pause promptly');
                    await stableOled('Paused from wheel', (frame) => frame.slice(2, 9) === '0110110');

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
                    // Pause, browse, then return to the queue without restarting audio.
                    const title = (frame) => frame && Array.from({ length: 7 }, (_, y) =>
                        frame.slice(y * 128 + 13, (y + 1) * 128)).join('');
                    const playing = await stableOled('Now Playing after restart',
                        (frame) => title(frame) !== title(listing), { interval: 12 });
                    await page.keyboard.press('Space');
                    const pause = (await snapshot(page)).inputs.Space;
                    const pauseMs = await quietAfter(page, waitFor, pause, 'Pause before browsing');
                    assert.ok(pauseMs <= pauseLimitMs, 'Pause did not mute promptly');
                    const paused = await stableOled('Paused track',
                        (frame) => title(frame) === title(playing)
                            && frame.slice(2, 9) === '0110110');
                    await page.keyboard.press('Escape');
                    await stableOled('Browse while paused',
                        (frame) => title(frame) !== title(paused) && frame !== listing);
                    await page.keyboard.press('Space');
                    const back = (await snapshot(page)).inputs.Space;
                    await stableOled('Return to the same paused position', (frame) => frame === paused);
                    assert.equal(await quietAfter(page, waitFor, back, 'Return while paused'), 0);
                    await startTrack(page, waitFor);
                    await page.keyboard.press('Escape');
                    await stableOled('Back keeps playing in the track list', (frame) =>
                        title(frame) !== title(playing) && frame !== listing
                        && frame.slice(7 * 128, 8 * 128) === '0' + '1'.repeat(126) + '0');
                    const afterBack = await snapshot(page);
                    assert.ok(afterBack.rows.slice(-12).some(hasSignal),
                        'Back interrupted playback');
                    await page.keyboard.press('Space');
                    await stableOled('Return to Now Playing', (frame) => title(frame) === title(playing));
                    await select();
                    assert.ok(await quietAfter(page, waitFor, (await snapshot(page)).inputs.Enter, 'Wheel pause after restart') <= pauseLimitMs);

                    const lateControls = [];
                    if (volumeMs > volumeOledLimitMs) lateControls.push('volume OLED response');
                    if (blurMuteMs > controlLimitMs) lateControls.push('focus-loss audio cutoff');
                    if (refocusMs > 0) lateControls.push('audio on refocus without Play');
                    if (restarted.startMs > startLimitMs) lateControls.push('Play after firmware restart');
                    assert.deepEqual(lateControls, [], 'Controls exceeded their timing or silence limits');
                }
                console.log(`PASS: ${name} ${check}`);
            } catch (error) {
                failures.push(`${name} ${check}: ${error.stack ?? error}`);
                console.error(failures.at(-1));
            } finally {
                if (profile) await profile();
            }
        }
    }
    await page.locator('#nano-sd-clear').click();
    await waitFor('clear virtual SD', async () => await canvas.getAttribute('data-nano-sd-count') === '0');
    return failures;
}
