import { smokeLive } from './web-smoke-live.mjs';
import assert from 'node:assert/strict';
import { createReadStream } from 'node:fs';
import { realpath, stat } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, resolve, sep } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';

const [build, playwright, executablePath] = process.argv.slice(2);
const timeout = 8_000;
const mount = '/opendac/';
const mimeTypes = new Map([
    ['.html', 'text/html; charset=utf-8'],
    ['.js', 'text/javascript; charset=utf-8'],
    ['.mjs', 'text/javascript; charset=utf-8'],
    ['.wasm', 'application/wasm'],
    ['.css', 'text/css; charset=utf-8'],
    ['.ttf', 'font/ttf'],
    ['.woff2', 'font/woff2'],
    ['.png', 'image/png'],
    ['.svg', 'image/svg+xml'],
]);

async function serveBuild(root) {
    root = await realpath(root);
    const server = createServer(async (request, response) => {
        try {
            const path = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
            if (!path.startsWith(mount)) {
                response.writeHead(404).end();
                return;
            }
            const relative = path.slice(mount.length);
            const file = await realpath(resolve(root, relative ? './' + relative : 'index.html'));
            const metadata = await stat(file);
            if (!file.startsWith(root + sep) || !metadata.isFile()) {
                response.writeHead(404).end();
                return;
            }
            response.writeHead(200, {
                'Content-Type': mimeTypes.get(extname(file)) ?? 'application/octet-stream',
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

function observeBrowser() {
    const smoke = globalThis.openDacSmoke = {
        wasmInstances: 0,
        audioStarts: 0,
        audioStops: 0,
    };
    for (const name of ['instantiate', 'instantiateStreaming']) {
        const original = WebAssembly[name];
        WebAssembly[name] = async function (...args) {
            const result = await Reflect.apply(original, this, args);
            smoke.wasmInstances++;
            return result;
        };
    }
    const running = new Set();
    smoke.audio = () => ({
        starts: smoke.audioStarts,
        stops: smoke.audioStops,
        running: running.size,
        unlocked: Array.from(running).some((source) => source.context.state === 'running'),
    });
    // AudioBufferSourceNode has its own start() overload. Observe both types
    // used for tone playback without replacing the audio graph or its clock.
    for (const prototype of [AudioBufferSourceNode.prototype, OscillatorNode.prototype]) {
        const original = prototype.start;
        prototype.start = function (...args) {
            const result = Reflect.apply(original, this, args);
            running.add(this);
            smoke.audioStarts++;
            this.addEventListener('ended', () => {
                running.delete(this);
                smoke.audioStops++;
            }, { once: true });
            return result;
        };
    }
}

async function waitFor(label, check, errors) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
        if (errors.length) {
            throw new Error(errors.join('\n'));
        }
        const result = await check();
        if (result) {
            return result;
        }
        await delay(100);
    }
    throw new Error(`Timed out waiting for ${label}`);
}

// Panel geometry from sim/src/panel.rs and sim/src/panel/display.rs.
// The browser centers an aspect-fitted 1120 × 516 panel inside the canvas.
async function panelGeometry(canvas) {
    const box = await canvas.boundingBox();
    assert.ok(box, 'The OpenDAC canvas must be visible');
    const scale = Math.min(box.width / 1120, box.height / 516);
    return {
        x: box.x + (box.width - 1120 * scale) / 2,
        y: box.y + (box.height - 516 * scale) / 2,
        scale,
    };
}

// Read the actual composited OLED so this also works with a WebGL renderer.
async function readOled(page, canvas) {
    const { x, y, scale } = await panelGeometry(canvas);
    const png = await page.screenshot({
        clip: {
            x: Math.round(x + 330 * scale),
            y: Math.round(y + 226 * scale),
            width: Math.round(256 * scale),
            height: Math.round(64 * scale),
        },
        timeout,
    });
    const pixels = await page.evaluate(async (encoded) => {
        const bytes = Uint8Array.from(atob(encoded), (value) => value.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
        const image = new OffscreenCanvas(128, 32);
        const context = image.getContext('2d');
        context.imageSmoothingEnabled = false;
        context.drawImage(bitmap, 0, 0, 128, 32);
        bitmap.close();
        const rgba = context.getImageData(0, 0, 128, 32).data;
        const cells = [];
        for (let i = 0; i < rgba.length; i += 4) {
            cells.push(rgba[i] > 150 && rgba[i + 1] > 150 && rgba[i + 2] > 150 ? '1' : '0');
        }
        return cells.join('');
    }, png.toString('base64'));
    const lit = pixels.replaceAll('0', '').length;
    return lit >= 16 && lit <= pixels.length - 16 ? pixels : null;
}

function differentOled(before, after) {
    let changed = 0;
    for (let i = 0; i < before.length; i++) {
        if (before[i] !== after[i] && ++changed >= 4) {
            return true;
        }
    }
    return false;
}

function observeErrors(page, errors) {
    page.on('pageerror', (error) => errors.push(`Uncaught browser error: ${error.stack ?? error}`));
    page.on('crash', () => errors.push('Browser page crashed'));
    page.on('requestfailed', (request) => {
        errors.push(`Request failed: ${request.url()} (${request.failure()?.errorText})`);
    });
    page.on('response', (response) => {
        if (response.status() >= 400 && new URL(response.url()).pathname !== '/favicon.ico') {
            errors.push(`HTTP ${response.status()}: ${response.url()}`);
        }
    });
}

async function smoke(page, url, errors) {
    await page.addInitScript(observeBrowser);
    await page.goto(url, { waitUntil: 'load' });
    const canvas = page.locator('canvas#echolab');
    await canvas.waitFor();
    const wasmInstances = () => page.evaluate(() => globalThis.openDacSmoke.wasmInstances);
    const audio = () => page.evaluate(() => globalThis.openDacSmoke.audio());
    await waitFor('WebAssembly instantiation', wasmInstances, errors);
    const oled = () => readOled(page, canvas);
    const rendered = () => waitFor('a nonblank OLED', oled, errors);
    const changed = async (before, label) => {
        return waitFor(label, async () => {
            const after = await oled();
            return after && differentOled(before, after) && after;
        }, errors);
    };
    // Wait for startup without assuming the OLED is above the fold.
    await page.locator('#music-folder:enabled').waitFor();
    const startup = await page.evaluate(() => ({
        scroll: window.scrollY,
        focused: document.activeElement === document.querySelector('#echolab'),
        headerVisible: document.querySelector('.site-header').getBoundingClientRect().top >= 0,
    }));
    assert.deepEqual(startup, { scroll: 0, focused: false, headerVisible: true },
        'Loading the simulator must leave the header visible without taking focus');
    await page.locator('.jump').click();
    assert.ok(await canvas.evaluate(element => element === document.activeElement),
        'Try the simulator should focus the panel for keyboard controls');
    const home = await rendered();
    console.log('PASS: WebAssembly instantiated and rendered a nonblank OLED');
    const returned = (before, label) => waitFor(label, async () => (await oled()) === before, errors);

    await page.keyboard.press('Enter');
    const folders = await changed(home, 'the Player library with Folders highlighted');
    await page.keyboard.press('ArrowDown');
    await changed(folders, 'the Albums library option');
    await page.keyboard.press('ArrowUp');
    await returned(folders, 'the Folders library option to return');
    await page.keyboard.press('Enter');
    await changed(folders, 'the Local Folder source');
    await page.keyboard.press('Escape');
    await returned(folders, 'the library root to return');
    await page.keyboard.press('Escape');
    await returned(home, 'Home with Player highlighted');

    await page.keyboard.press('ArrowDown');
    const highlighted = await changed(home, 'Tools to be highlighted on Home');
    const { x, y, scale } = await panelGeometry(canvas);
    await page.mouse.click(x + 113 * scale, y + 258 * scale);
    const tools = await changed(highlighted, 'the Tools group');
    await page.keyboard.press('Enter');
    const tone = await changed(tools, 'the Sine Tone screen');
    await page.keyboard.press('ArrowDown');
    await changed(tone, 'the tone frequency to change');
    await page.keyboard.press('ArrowUp');
    await returned(tone, 'the original frequency to return');
    assert.equal((await audio()).starts, 0, 'Navigation must be silent');
    console.log('PASS: Keyboard navigation, a wheel click, and frequency adjustment changed the OLED');

    await page.keyboard.press('Space');
    await waitFor('a running Web Audio context and source', async () => (await audio()).unlocked, errors);
    await delay(300);
    const active = await audio();
    assert.ok(active.unlocked, 'Tone stopped without a second Play press');
    await page.keyboard.press('Space');
    await waitFor('the Web Audio sources to stop', async () => {
        const state = await audio();
        return state.running === 0 && state.stops >= active.starts;
    }, errors);
    const stopped = await audio();
    await delay(300);
    assert.equal((await audio()).starts, stopped.starts, 'Audio restarted after stop');
    await page.keyboard.press('Escape');
    await returned(tools, 'the Tools group to return');
    await page.keyboard.press('Escape');
    await returned(highlighted, 'Home with Tools highlighted');
    if (errors.length) {
        throw new Error(errors.join('\n'));
    }
    console.log('PASS: Tone started and stopped with browser audio muted');
    console.log('PASS: Player library and Tools group navigation returned to Home');
}

let server;
let browser;
try {
    const { chromium } = await import(pathToFileURL(resolve(playwright)));
    server = await serveBuild(build);
    browser = await chromium.launch({
        executablePath: executablePath || undefined,
        headless: true,
        args: ['--mute-audio'],
    });
    const url = `http://127.0.0.1:${server.address().port}${mount}`;
    for (const scenario of [smoke, (page, url) => smokeLive(page, url, panelGeometry)]) {
        const page = await browser.newPage({
            // Exercise the initial header with the OLED below the viewport.
            viewport: { width: 1280, height: scenario === smoke ? 560 : 720 },
            deviceScaleFactor: 1,
        });
        page.setDefaultTimeout(timeout);
        const errors = [];
        observeErrors(page, errors);
        try {
            await scenario(page, url, errors);
            if (errors.length) {
                throw new Error(errors.join('\n'));
            }
        } catch (error) {
            throw new Error([error.message, ...errors.filter((entry) => !error.message.includes(entry))]
                .join('\n'), { cause: error });
        } finally {
            await page.close();
        }
    }
    console.log('PASS: No uncaught browser errors or failed build asset requests');
} catch (error) {
    console.error(`Web smoke failed: ${error.message}`);
    process.exitCode = 1;
} finally {
    try {
        await browser?.close();
    } finally {
        server?.close();
    }
}
