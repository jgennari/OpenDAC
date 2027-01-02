import { smokeInstaller } from "./web-smoke-installer.mjs";
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { mkdtemp, readFile, realpath, rm, stat } from 'node:fs/promises';
import { createServer } from 'node:http';
import { cpus, tmpdir } from 'node:os';
import { basename, extname, join, resolve, sep } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';
import { audioFixtures, installCapture, verifyAudio, verifyLiveTone } from './nano-smoke-audio.mjs';

const [build, playwright, executablePath, ...args] = process.argv.slice(2);
const release = args[0] === '--release' ? args[1] : null;
const images = release ? [resolve(build, 'firmware/player.bin')] : args;
const rollback = process.env.NANO_SMOKE_ROLLBACK;
const [major, minor, patch] = release?.slice(1).split('.').map(Number) ?? [];
// Local distribution builds use v0.0.0. Imported files have no reliable version label.
const checkLiveTools = release === 'v0.0.0' || major > 0 || minor > 3
    || (minor === 3 && patch >= 2) || process.env.NANO_SMOKE_LIVE_TOOLS === '1';
const checkSettingsEq = release === 'v0.0.0' || major > 0 || minor > 7
    || (minor === 7 && patch >= 4) || process.env.NANO_SMOKE_SETTINGS_EQ === '1';
const timeout = 35_000;
const mount = '/opendac/';
const captureModule = '__nano-smoke-capture.js';
const types = {
    '.css': 'text/css',
    '.html': 'text/html',
    '.js': 'text/javascript',
    '.json': 'application/json',
    '.png': 'image/png',
    '.svg': 'image/svg+xml',
    '.ttf': 'font/ttf',
    '.wasm': 'application/wasm',
    '.woff2': 'font/woff2',
};

async function homeReference(path) {
    const bytes = await readFile(new URL(path, import.meta.url));
    return [...bytes].map((byte) => byte.toString(2).padStart(8, '0')).join('');
}

async function serveBuild(root) {
    root = await realpath(root);
    const capture = await readFile(new URL('./nano-smoke-capture.js', import.meta.url));
    const server = createServer(async (request, response) => {
        try {
            const path = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
            if (!path.startsWith(mount)) {
                response.writeHead(404).end();
                return;
            }
            const relative = path.slice(mount.length) || 'index.html';
            if (relative === captureModule) {
                response.writeHead(200, { 'Content-Type': 'text/javascript' }).end(capture);
                return;
            }
            const file = await realpath(resolve(root, './' + relative));
            const metadata = await stat(file);
            if (!file.startsWith(root + sep) || !metadata.isFile()) {
                response.writeHead(404).end();
                return;
            }
            response.writeHead(200, {
                'Content-Type': types[extname(file)] ?? 'application/octet-stream',
                'Content-Length': metadata.size,
            });
            createReadStream(file).on('error', () => response.destroy()).pipe(response);
        } catch {
            response.writeHead(404).end();
        }
    });
    await new Promise((accept, reject) => {
        server.once('error', reject);
        server.listen(0, '127.0.0.1', accept);
    });
    return server;
}

function observeErrors(page, errors, expectedMissing) {
    page.on('pageerror', (error) => errors.push(`Uncaught browser error: ${error.stack ?? error}`));
    page.on('console', (message) => {
        const url = message.location().url;
        const expected404 = url === expectedMissing && /\b404\b/.test(message.text());
        if (message.type() === 'error' && !url.endsWith('/favicon.ico') && !expected404) {
            errors.push(`Console error: ${message.text()}`);
        }
    });
    page.on('crash', () => errors.push('Browser page crashed'));
    page.on('requestfailed', (request) => {
        const failure = request.failure()?.errorText;
        // Chromium can abort the body after the fetch handler rejects the expected 404.
        if (request.url() === expectedMissing && failure === 'net::ERR_ABORTED') return;
        errors.push(`Request failed: ${request.url()} (${failure})`);
    });
    page.on('response', (response) => {
        if (response.status() >= 400 && new URL(response.url()).pathname !== '/favicon.ico'
            && !(response.status() === 404 && response.url() === expectedMissing)) {
            errors.push(`HTTP ${response.status()}: ${response.url()}`);
        }
    });
}

// Include transient changes between Playwright checks, including an unexpected boot followed by a failure.
async function watchForFirmwareBoot(page) {
    await page.addInitScript(() => {
        window.nanoSmokeBooted = false;
        new MutationObserver((records) => {
            if (records.some(({ target, oldValue }) => target.id === 'opendac'
                && (oldValue === 'nano' || target.dataset.mode === 'nano'))) {
                window.nanoSmokeBooted = true;
            }
        }).observe(document, {
            subtree: true,
            attributes: true,
            attributeFilter: ['data-mode'],
            attributeOldValue: true,
        });
    });
}

async function assertFirmwareIdle(page) {
    const canvas = page.locator('#opendac');
    assert.equal(await canvas.getAttribute('data-mode'), 'idle');
    assert.equal(await canvas.getAttribute('data-nano-index'), null);
    assert.equal(await page.evaluate(() => window.nanoSmokeBooted), false, 'Firmware booted before Run was clicked');
}

// Sample the OLED from the composited panel, including WebGL output.
async function readOled(page, canvas) {
    const box = await canvas.boundingBox();
    assert.ok(box, 'Canvas must be visible');
    const scale = Math.min(box.width / 1120, box.height / 516);
    const png = await page.screenshot({
        clip: {
            x: Math.round(box.x + (box.width - 1120 * scale) / 2 + 534 * scale),
            y: Math.round(box.y + (box.height - 516 * scale) / 2 + 226 * scale),
            width: Math.round(256 * scale),
            height: Math.round(64 * scale),
        },
        timeout,
    });
    return page.evaluate(async (encoded) => {
        const bytes = Uint8Array.from(atob(encoded), (value) => value.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
        const sample = new OffscreenCanvas(128, 32).getContext('2d');
        sample.imageSmoothingEnabled = false;
        sample.drawImage(bitmap, 0, 0, 128, 32);
        bitmap.close();
        const rgba = sample.getImageData(0, 0, 128, 32).data;
        let pixels = '';
        let lit = 0;
        for (let i = 0; i < rgba.length; i += 4) {
            const on = rgba[i] > 150 && rgba[i + 1] > 150 && rgba[i + 2] > 150;
            pixels += on ? '1' : '0';
            lit += Number(on);
        }
        return lit >= 16 && lit <= pixels.length - 16 ? pixels : null;
    }, png.toString('base64'));
}

// Read the rendered software canvas in one browser round trip when timing controls.
function readCanvasOled(page) {
    return page.evaluate(() => {
        const canvas = document.querySelector('#opendac');
        const { width, height } = canvas;
        const scale = Math.min(width / 1120, height / 516);
        const x = Math.floor((width - 1120 * scale) / 2 + 534 * scale);
        const y = Math.floor((height - 516 * scale) / 2 + 226 * scale);
        const context = canvas.getContext('2d');
        const image = context.getImageData(x, y, Math.ceil(256 * scale), Math.ceil(64 * scale));
        let pixels = '';
        let lit = 0;
        for (let row = 0; row < 32; row++) {
            for (let column = 0; column < 128; column++) {
                const offset = 4 * (Math.floor((2 * row + 1) * scale) * image.width
                    + Math.floor((2 * column + 1) * scale));
                const on = image.data[offset] > 150 && image.data[offset + 1] > 150 && image.data[offset + 2] > 150;
                pixels += on ? '1' : '0';
                lit += Number(on);
            }
        }
        return lit >= 16 && lit <= pixels.length - 16 ? pixels : null;
    });
}

function describe(pixels) {
    const hash = createHash('sha256').update(pixels).digest('hex').slice(0, 16);
    const lit = pixels.replaceAll('0', '').length;
    return `${hash} (${lit} lit pixels)`;
}

function differentOled(before, after) {
    let changes = 0;
    for (let index = 0; index < before.length; index++) {
        if (before[index] !== after[index] && ++changes >= 4) return true;
    }
    return false;
}

async function verifySettingsEqualizer(page, { stableOled, select, toolsCard }) {
    const matchesRows = (frame, x, y, width, rows) => rows.every((bits, row) => {
        const start = 128 * (y + row) + x;
        return frame.slice(start, start + width) === bits.toString(2).padStart(width, '0');
    });
    const isEqualizerCard = (frame) => matchesRows(frame, 24, 24, 28,
        [0xf3019ef, 0x8482508, 0xe4825ce, 0x8582508, 0xf381908]); // EQ OFF
    const isEqualizerOverview = (frame) => matchesRows(frame, 112, 0, 14,
        [0x19ef, 0x2508, 0x25ce, 0x2508, 0x1908].map((bits) => 0x3fff ^ bits)); // Inverted OFF
    async function rotate(key, before, label) {
        await page.keyboard.press(key);
        return stableOled(label, (frame) => differentOled(before, frame));
    }
    const usb = await rotate('ArrowDown', toolsCard, 'USB on Home');
    const settingsCard = await rotate('ArrowDown', usb, 'Settings on Home');
    await select();
    let setting = await stableOled('Settings list', (frame) => differentOled(settingsCard, frame));
    for (let index = 1; index < 6; index++) {
        setting = await rotate('ArrowDown', setting, `Settings card at index ${index}`);
    }
    await page.keyboard.press('ArrowDown');
    // Older images have no Display card before Equalizer.
    const sixth = await stableOled('Settings card at index 6', (frame) => differentOled(setting, frame));
    if (!isEqualizerCard(sixth)) await page.keyboard.press('ArrowDown');
    await stableOled('Settings Equalizer', isEqualizerCard);
    await select();
    await stableOled('Equalizer overview', isEqualizerOverview);
    await page.keyboard.press('Escape');
    await stableOled('Equalizer Back returns to Settings', isEqualizerCard);
    await page.keyboard.press('Escape');
    await stableOled('Settings Back returns to Home', (frame) => frame === settingsCard);
    await rotate('ArrowUp', settingsCard, 'USB on Home after Settings');
    await page.keyboard.press('ArrowUp');
    await stableOled('Tools on Home after Settings', (frame) => frame === toolsCard);
}

async function smoke(page, url, errors, fixtures) {
    const canvas = page.locator('#opendac');
    const input = page.locator('#firmware-files');
    const version = page.locator('#firmware-version');
    const run = page.locator('#firmware-run');
    const firmwareError = page.locator('#firmware-error');
    const nanoStatus = page.locator('#nano-status');
    const readStatus = () => nanoStatus.textContent();
    const mode = () => canvas.getAttribute('data-mode');
    const failures = [];
    const inputSession = await page.context().newCDPSession(page);
    const select = () => {
        // Send the trusted pair together so the emulator sees a tap of the wheel.
        const key = { key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 };
        return Promise.all([
            inputSession.send('Input.dispatchKeyEvent', { ...key, type: 'rawKeyDown' }),
            inputSession.send('Input.dispatchKeyEvent', { ...key, type: 'keyUp' }),
        ]);
    };

    async function waitFor(label, check, { allowFirmwareError = false, interval = 100 } = {}) {
        const deadline = Date.now() + timeout;
        while (Date.now() < deadline) {
            assert.deepEqual(errors, []);
            const status = await readStatus();
            if (!allowFirmwareError && status) {
                throw new Error(`${label}: ${status}`);
            }
            const result = await check();
            if (result) return result;
            await delay(interval);
        }
        throw new Error(`Timed out waiting for ${label}. Mode: ${await mode()}; firmware: ${await readStatus()}; import error: ${await firmwareError.textContent()}`);
    }

    async function stableOled(label, matches = () => true, { samples = 2, ...options } = {}) {
        let previous;
        let consecutive = 0;
        return waitFor(label, async () => {
            const pixels = await readCanvasOled(page);
            consecutive = pixels && pixels === previous ? consecutive + 1 : 1;
            previous = pixels;
            return pixels && consecutive >= samples && matches(pixels) && pixels;
        }, options);
    }

    await page.goto(url, { waitUntil: 'load' });
    await page.locator('#firmware-import').waitFor({ state: 'visible' });
    if (release) {
        assert.equal(await page.locator('meta[name="opendac-firmware"]').getAttribute('content'), release);
        await waitFor(`automatic firmware boot for ${release}`, async () => {
            assert.equal(await page.locator('#firmware-release-error').textContent(), '');
            return await mode() === 'nano';
        });
        const selected = version.locator('option:checked');
        const label = await selected.textContent();
        // Match a whole release tag so v1.2.3 cannot pass for v1.2.30.
        const tags = label.match(/v[\w.+-]+/g) ?? [];
        assert.ok(tags.includes(release), `Unexpected selected firmware option: ${label}`);
        assert.equal(await selected.getAttribute('value'), '0');
        console.log(`PASS: ${release} booted with firmware controls visible`);
    } else {
        await waitFor('idle emulator', async () => await mode() === 'idle');
    }

    await waitFor('firmware import enabled', async () => {
        assert.equal(await firmwareError.textContent(), '', 'Firmware imports must be available');
        return page.locator('#firmware-import').isEnabled();
    });

    if (!release) {
        for (const [index, image] of images.entries()) {
            await input.setInputFiles(resolve(image));
            await waitFor(`import of ${image}`, async () =>
                await version.locator(`option[value="${index}"]`).count() > 0);
            assert.equal(await firmwareError.textContent(), '');
            const label = await version.locator(`option[value="${index}"]`).textContent();
            assert.ok(label.includes(basename(image)), `Unexpected firmware option: ${label}`);
        }
        await assertFirmwareIdle(page);
        console.log(`PASS: Imported ${images.length} compiled firmware files without booting`);
    }

    const fourCardHome = await homeReference('../src/ui/display/reference/battery-home.mono');
    const v073Home = await homeReference('../src/ui/display/reference/battery-home-sound.mono');
    const expectedHomes = release ? [release === 'v0.7.3' ? v073Home : fourCardHome]
        : checkSettingsEq ? [fourCardHome] : [fourCardHome, v073Home];
    const traces = new Set();
    let primaryHome;
    for (const [index, image] of images.entries()) {
        if (!release) {
            await version.selectOption(String(index));
            await run.click();
        }
        await waitFor(`Nano mode with firmware index ${index}`, async () =>
            await mode() === 'nano' && await canvas.getAttribute('data-nano-index') === String(index));
        const activeIndex = await canvas.getAttribute('data-nano-index');
        if (activeIndex !== String(index)) {
            failures.push(`Expected active firmware index ${index}, received ${activeIndex}`);
        }
        // Boot may expose the splash or a partial page for two samples.
        const home = await stableOled(`firmware ${index} home OLED`,
            (frame) => index !== 0 || expectedHomes.includes(frame));
        await canvas.scrollIntoViewIfNeeded();
        assert.ok(await readOled(page, canvas), 'The OLED must also be visible in the composited page');
        if (index === 0) {
            primaryHome = home;
            const read = () => readCanvasOled(page);
            failures.push(...await verifyAudio(page, fixtures, {
                home, waitFor, stableOled, readOled: read, select,
            }));
            await stableOled('Home after clearing virtual SD', (frame) => frame === home);
        }
        await canvas.focus();
        await page.keyboard.press('ArrowDown');
        let rotated = await stableOled(`firmware ${index} wheel navigation`,
            (frame) => differentOled(home, frame));
        if (home === v073Home) {
            const sound = rotated;
            await page.keyboard.press('ArrowDown');
            rotated = await stableOled(`firmware ${index} Tools card`,
                (frame) => differentOled(sound, frame) && differentOled(home, frame));
        }
        await select();
        // A partially transferred Tools list can persist for two samples.
        // Keep a longer reference before comparing the exact pixels on re-entry.
        const selected = await stableOled(`firmware ${index} menu selection`,
            (frame) => differentOled(home, frame) && differentOled(rotated, frame), { samples: 5 });
        await page.keyboard.press('Escape');
        await stableOled(`firmware ${index} back navigation`, (frame) => frame === rotated);
        const fileHash = createHash('sha256').update(await readFile(image)).digest('hex');
        traces.add(home + rotated + selected);
        console.log(`PASS: ${image} (SHA-256 ${fileHash}) booted and navigated. OLED home ${describe(home)}, wheel ${describe(rotated)}, select ${describe(selected)}`);
        if (index === 0 && checkSettingsEq) {
            await verifySettingsEqualizer(page, { stableOled, select, toolsCard: rotated });
        }
        if (index === 0 && checkLiveTools) {
            await select();
            await stableOled('Tools list', (frame) => frame === selected);
            await verifyLiveTone(page, { waitFor, stableOled, select, tools: selected });
        }
        const restart = page.locator('#firmware-restart');
        if (await restart.isEnabled()) {
            await restart.click();
            await stableOled(`firmware ${index} home OLED after restart`, (frame) => frame === home);
            assert.equal(await canvas.getAttribute('data-nano-index'), String(index));
            console.log(`PASS: Restart restored firmware ${index}'s home OLED`);
        } else {
            failures.push(`Restart disabled for running firmware ${index}`);
        }
    }
    if (images.length > 1) {
        assert.ok(traces.size >= 2, 'Expected distinct OLED output between the firmware builds');
        console.log(`PASS: Switching firmware produced ${traces.size} distinct OLED traces`);
    }
    if (rollback || images.length > 1) {
        const index = rollback ? images.length : images.length - 1;
        if (rollback) {
            const previous = await readFile(rollback);
            assert.ok(!previous.equals(await readFile(images[0])), 'Rollback image duplicates the current firmware file');
            await input.setInputFiles(resolve(rollback));
            await waitFor('prior release imported', async () => await version.locator(`option[value="${index}"]`).count() > 0);
            assert.equal(await firmwareError.textContent(), '');
            await version.selectOption(String(index));
            await run.click();
            await waitFor('prior release active', async () => await canvas.getAttribute('data-nano-index') === String(index));
            const priorHome = await stableOled('prior release Home');
            await canvas.focus();
            await page.keyboard.press('ArrowDown');
            await stableOled('prior release remains interactive', (frame) => differentOled(priorHome, frame));
        }
        await version.selectOption('0');
        await run.click();
        await waitFor('current firmware active after rollback', async () => await canvas.getAttribute('data-nano-index') === '0');
        await stableOled('current Home after rollback', (frame) => frame === primaryHome);
        console.log('PASS: Booted prior firmware and restored the current firmware');
    }

    const beforeInvalid = await stableOled('OLED before invalid import');
    const activeIndex = await canvas.getAttribute('data-nano-index');
    const selectedVersion = await version.inputValue();
    const optionCount = await version.locator('option').count();
    await input.setInputFiles({
        name: 'invalid-player.elf',
        mimeType: 'application/octet-stream',
        buffer: Buffer.from('This is not a Nano firmware image.'),
    });
    const errorMessage = await waitFor('invalid firmware rejected', async () => {
        const message = (await firmwareError.textContent()) || (await readStatus());
        return message.includes('invalid-player.elf') && message.replace('invalid-player.elf', '')
            .match(/invalid|could not load|unsupported|unrecognized|too (short|small)|expected/i) && message;
    }, { allowFirmwareError: true });
    assert.equal(await mode(), 'nano');
    assert.equal(await canvas.getAttribute('data-nano-index'), activeIndex);
    assert.equal(await version.inputValue(), selectedVersion, 'Invalid import changed the selected firmware');
    await stableOled('active OLED preserved after invalid import', (frame) => frame === beforeInvalid,
        { allowFirmwareError: true });
    await canvas.focus();
    await page.keyboard.press('ArrowDown');
    await stableOled('guest remains interactive after invalid import',
        (frame) => differentOled(beforeInvalid, frame), { allowFirmwareError: true });
    console.log(`PASS: Invalid image rejected and active guest remained interactive. ${errorMessage}`);
    if (await version.locator('option').count() !== optionCount) {
        failures.push('Invalid firmware was listed as a selectable version');
    }

    assert.deepEqual(errors, []);
    return failures;
}

async function newSmokePage(browser, url, errors, expectedMissing) {
    const page = await browser.newPage({
        viewport: { width: 1280, height: 900 },
        deviceScaleFactor: 1,
    });
    page.setDefaultTimeout(timeout);
    observeErrors(page, errors, expectedMissing);
    await page.route('**/*', (route) =>
        route.request().url().startsWith(url) ? route.continue() : route.abort());
    await watchForFirmwareBoot(page);
    return page;
}

async function smokeUnavailableRelease(browser, url, errors, scenario) {
    const imageUrl = new URL('firmware/player.bin', url).href;
    const manifestUrl = new URL('firmware/latest.json', url).href;
    const missing = scenario === 'missing binary';
    const page = await newSmokePage(browser, url, errors, missing ? imageUrl : undefined);
    try {
        const original = await readFile(images[0]);
        const modified = Buffer.from(original);
        const manifest = JSON.parse(await readFile(resolve(build, 'firmware/latest.json'), 'utf8'));
        const oversizeManifest = scenario === 'oversize manifest';
        const invalidSlot = scenario === 'invalid slot with matching SHA-256';
        const invalidCompanion = scenario === 'invalid companion with matching SHA-256';
        let expectedError;
        if (missing) {
            expectedError = /player\.bin.*HTTP 404/i;
        } else if (oversizeManifest) {
            manifest.size++;
            expectedError = /manifest has an invalid.*size/i;
        } else if (invalidSlot) {
            modified[0x1f8] ^= 1;
            manifest.sha256 = createHash('sha256').update(modified).digest('hex');
            expectedError = /noncanonical Nano slot layout/i;
        } else if (invalidCompanion) {
            const companionOffset = 0x200 + modified.readUInt32LE(0x228) - modified.readUInt32LE(0x200);
            modified[companionOffset] ^= 1;
            manifest.sha256 = createHash('sha256').update(modified).digest('hex');
            expectedError = /resident companion checksum mismatch/i;
        } else if (scenario === 'oversize binary') {
            expectedError = /firmware size mismatch/i;
        } else {
            // Keep the slot size and header valid while changing the manifest digest.
            modified[modified.length - 1] ^= 1;
            expectedError = /SHA-256 mismatch/i;
        }
        if (oversizeManifest || invalidSlot || invalidCompanion) {
            await page.route(manifestUrl, (route) => route.fulfill({ json: manifest }));
        }
        const body = scenario === 'oversize binary' ? Buffer.concat([modified, Buffer.alloc(1)]) : modified;
        let requested = false;
        await page.route(imageUrl, (route) => {
            requested = true;
            return missing
                ? route.fulfill({ status: 404 })
                : route.fulfill({ contentType: 'application/octet-stream', body });
        });
        await page.goto(url, { waitUntil: 'load' });
        const releaseError = page.locator('#firmware-release-error');
        await page.waitForFunction(() => document.querySelector('#firmware-release-error').textContent.trim());
        assert.ok(await releaseError.isVisible(), 'Release error must be visible');
        assert.ok(await page.locator('#firmware-import').isVisible(), 'Local firmware import must be visible');
        const error = await releaseError.textContent();
        assert.equal(requested, !oversizeManifest, `Unexpected binary request behavior for ${scenario}`);
        assert.match(error, expectedError);
        await page.waitForFunction(() => !document.querySelector('#firmware-import').disabled);
        const run = page.locator('#firmware-run');
        const options = page.locator('#firmware-version option');
        assert.equal(await run.isEnabled(), false);
        assert.deepEqual(await options.evaluateAll((entries) => entries.map((entry) => entry.value)), ['']);
        await assertFirmwareIdle(page);
        assert.deepEqual(errors, []);
        console.log(`PASS: ${scenario} failed closed. ${error}`);

        await page.locator('#firmware-files').setInputFiles(images[0]);
        await page.waitForFunction(() => !document.querySelector('#firmware-run').disabled);
        assert.match(await page.locator('#firmware-version option:checked').textContent(), /player\.bin/);
        await assertFirmwareIdle(page);
        await run.click();
        await page.waitForFunction(() => document.querySelector('#opendac').dataset.mode === 'nano');
        assert.deepEqual(errors, []);
        assert.ok(await page.locator('#installer-launch').isDisabled(), 'Local imports must never enable installation');
        console.log(`PASS: Local player.bin import and Run worked after the ${scenario}`);
    } finally {
        await page.context().close();
    }
}

let server;
let browser;
let fixtureDirectory;
const errors = [];
try {
    fixtureDirectory = await mkdtemp(join(tmpdir(), 'opendac-nano-smoke-'));
    const fixtures = audioFixtures(fixtureDirectory);
    const { chromium } = await import(pathToFileURL(resolve(playwright)));
    server = await serveBuild(build);
    browser = await chromium.launch({
        executablePath: executablePath || undefined,
        headless: true,
        args: ['--mute-audio', '--disable-audio-output', '--disable-blink-features=WebHID'],
    });
    const url = `http://127.0.0.1:${server.address().port}${mount}`;
    const page = await newSmokePage(browser, url, errors);
    await installCapture(page, new URL(captureModule, url).href);
    console.log(`Nano smoke: serving ${resolve(build)} at ${url} in Chromium ${browser.version()} on ${process.platform}/${process.arch} (${cpus()[0]?.model ?? 'unknown CPU'})`);
    const failures = await smoke(page, url, errors, fixtures).catch((error) => {
        console.error(error.stack ?? error);
        return [error.message];
    });
    if (release) {
        await page.context().close();
        await smokeInstaller(browser, url, pathToFileURL(resolve(build) + sep));
        for (const scenario of [
            'missing binary', 'corrupt binary', 'oversize manifest', 'oversize binary',
            'invalid slot with matching SHA-256', 'invalid companion with matching SHA-256',
        ]) {
            try {
                await smokeUnavailableRelease(browser, url, errors, scenario);
            } catch (error) {
                console.error(error.stack ?? error);
                failures.push(error.message);
            }
        }
    }
    assert.deepEqual(errors, []);
    console.log('PASS: No browser, console or build asset errors');
    assert.deepEqual(failures, [], 'Nano smoke failures');
} catch (error) {
    console.error(`Nano smoke failed: ${error.stack ?? error}`);
    for (const entry of errors) console.error(entry);
    process.exitCode = 1;
} finally {
    try {
        await browser?.close();
    } finally {
        server?.close();
        if (fixtureDirectory) await rm(fixtureDirectory, { recursive: true, force: true });
    }
}
