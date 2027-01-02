import { readCanvasOled } from './canvas-oled.mjs';
import { smokeDevice } from './web-smoke-device.mjs';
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
const edgeUserAgent = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 '
    + '(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0';
const mimeTypes = new Map([
    ['.html', 'text/html; charset=utf-8'],
    ['.js', 'text/javascript; charset=utf-8'],
    ['.mjs', 'text/javascript; charset=utf-8'],
    ['.json', 'application/json'],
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
    globalThis.openDacWasmInstances = 0;
    for (const name of ['instantiate', 'instantiateStreaming']) {
        const original = WebAssembly[name];
        WebAssembly[name] = async function (...args) {
            const result = await Reflect.apply(original, this, args);
            globalThis.openDacWasmInstances++;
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
async function readOled(page, canvas, right = true) {
    const { x, y, scale } = await panelGeometry(canvas);
    const png = await page.screenshot({
        clip: {
            x: Math.round(x + (right ? 534 : 330) * scale),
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

async function checkWheel(page, canvas, errors) {
    await canvas.scrollIntoViewIfNeeded();
    const { x, y, scale } = await panelGeometry(canvas);
    const scroll = await page.evaluate(() => scrollY);
    let uprightHome;
    for (const right of [true, false]) {
        if (!right) await page.keyboard.press('r');
        await page.mouse.move(x + (right ? 1010 : 110) * scale, y + 258 * scale);
        await waitFor('wheel hit test', () => canvas.evaluate(c => c.hasAttribute('data-wheel-hover')), errors);
        // Ignore the status bar and wait for the menu to settle after boot.
        const menu = async () => {
            const pixels = await readCanvasOled(page, right);
            return (right ? pixels : pixels?.split('').reverse().join(''))?.slice(128 * 9);
        };
        await delay(500);
        // Compare actual canvas pixels before browser scaling. Wait for the
        // rotated frame so a partially presented page cannot count as Home.
        const home = await waitFor('upright home card in both orientations', async () => {
            const frame = await menu();
            return (right || frame === uprightHome) && frame;
        }, errors);
        if (right) uprightHome = home;
        // The firmware is still wheel-right when the case is upside down.
        await page.mouse.wheel(0, right ? 1 : -1);
        await waitFor('one small scroll to move the menu', async () => {
            const next = await menu();
            return next && next !== home;
        }, errors);
        await page.mouse.wheel(0, right ? -120 : 120);
        await waitFor('reverse scroll to restore home', async () => await menu() === home, errors);
        assert.equal(await page.evaluate(() => scrollY), scroll, 'Scrolling the wheel moved the page');
    }
    await page.reload();
    await waitFor('restored wheel-left image', () => readOled(page, canvas, false), errors);
    await canvas.focus();
    await page.keyboard.press('r');
    await waitFor('upright OLED', () => readOled(page, canvas), errors);
    await canvas.scrollIntoViewIfNeeded();
    const beforeScroll = await page.evaluate(() => scrollY);
    await page.mouse.move(x + 560 * scale, y + 258 * scale);
    await page.mouse.wheel(0, -60);
    await waitFor('page scrolling outside the wheel', () => page.evaluate(top => scrollY < top, beforeScroll), errors);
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

async function checkFeatures(page, nav) {
    const link = nav.getByRole('link', { name: 'Features', exact: true });
    const isMobile = page.viewportSize().width < 480;
    assert.equal(await link.getAttribute('href'), '#features');
    if (isMobile) {
        await link.tap();
    } else {
        await link.press('Enter');
    }
    assert.equal(new URL(page.url()).hash, '#features');

    const features = page.getByRole('region', { name: 'Features', exact: true });
    assert.equal(await features.getByRole('heading', { level: 2, name: 'Features' }).count(), 1);
    assert.equal(await features.getByRole('listitem').count(), 12);
    assert.ok(await features.evaluate(section => {
        const { top, bottom } = section.querySelector('h2').getBoundingClientRect();
        return top >= 0 && bottom <= window.innerHeight;
    }), 'The anchor should bring the Features heading into view');
    assert.ok(await features.evaluate(section => {
        const controls = document.querySelector('#firmware-panel');
        return section.getBoundingClientRect().top >= controls.getBoundingClientRect().bottom;
    }), 'Features should appear below the emulator controls');
    const columns = await features.getByRole('list').evaluate(list =>
        getComputedStyle(list).gridTemplateColumns.split(' ').length);
    assert.equal(columns, isMobile ? 1 : 3, 'The feature grid should adapt to the viewport');
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth === window.innerWidth),
        'The feature grid should fit the viewport');
}

async function smoke(page, url, errors) {
    await page.addInitScript(observeBrowser);
    await page.goto(url, { waitUntil: 'load' });
    const canvas = page.locator('canvas#opendac');
    await canvas.waitFor();
    await waitFor('WebAssembly instantiation',
        () => page.evaluate(() => globalThis.openDacWasmInstances), errors);
    await page.locator('#firmware-import:enabled').waitFor({ state: 'attached' });
    const release = await page.evaluate(() => document.querySelector('meta[name="opendac-firmware"]')?.content);
    const startup = await page.evaluate(() => ({
        scroll: window.scrollY,
        focused: document.activeElement === document.querySelector('#opendac'),
        headerVisible: document.querySelector('.site-header').getBoundingClientRect().top >= 0,
    }));
    assert.deepEqual(startup, { scroll: 0, focused: false, headerVisible: true },
        'The emulator must leave the header visible at startup');
    const nav = page.getByRole('navigation', { name: 'Main navigation' });
    assert.equal(await nav.getByRole('link', { name: 'GitHub' }).getAttribute('href'),
        'https://github.com/jgennari/OpenDAC');
    await checkEmulatorControls(page, canvas);
    await checkFirmwareSelect(page);
    assert.equal(await page.locator('#firmware-release-error').textContent(), '');
    if (release) {
        await waitFor(`automatic firmware boot for ${release}`,
            async () => await canvas.getAttribute('data-mode') === 'nano', errors);
        assert.equal(await canvas.getAttribute('data-nano-index'), '0');
        assert.deepEqual(await page.locator('#firmware-version option').allTextContents(),
            [`OpenDAC ${release}`], 'Only OpenDAC should be listed before local imports');
    } else {
        await waitFor('the idle emulator', async () => await canvas.getAttribute('data-mode') === 'idle', errors);
        assert.equal(await canvas.getAttribute('data-nano-index'), null);
    }

    assert.equal(await page.locator('#installer-help').count(), 0);
    const trigger = page.locator('#installer-trigger');
    const launch = trigger.locator('#installer-launch');
    assert.equal(await trigger.evaluate(element => element.tabIndex), await launch.isDisabled() ? 0 : -1,
        'Only a disabled installer should give its wrapper a tab stop');

    const emulatorLink = nav.getByRole('link', { name: 'Emulator', exact: true });
    assert.equal(await emulatorLink.getAttribute('href'), '#opendac');
    await emulatorLink.click();
    assert.ok(await canvas.evaluate(element => element === document.activeElement),
        'The emulator link should focus the canvas for keyboard controls');
    if (release) {
        await waitFor('a nonblank firmware OLED', () => readOled(page, canvas), errors);
        if (page.viewportSize().width >= 1000) await checkWheel(page, canvas, errors);
    }
    await checkFeatures(page, nav);
    console.log(release
        ? `PASS: WebAssembly instantiated and ${release} booted automatically`
        : 'PASS: WebAssembly instantiated and waited for a firmware image');
}

async function smokeInstallerOnEdge(page, url) {
    await page.addInitScript(() => {
        Object.defineProperty(navigator, 'usb', { value: { requestDevice() {} } });
    });
    await page.goto(url);
    await page.locator('#firmware-import:enabled').waitFor({ state: 'attached' });
    // Exercise the browser gate even when the build has no bundled release.
    await page.evaluate(async () => {
        const { configureInstaller } = await import('./installer.js');
        configureInstaller('smoke', new Uint8Array(11 * 1024 * 1024));
    });

    const header = page.locator('.site-header');
    const github = header.getByRole('link', { name: 'GitHub', exact: true });
    const trigger = header.locator('#installer-trigger');
    const launch = trigger.locator('#installer-launch');
    const tooltip = trigger.locator('#installer-tooltip');
    assert.equal((await launch.textContent()).trim(), 'Install on Nano');
    const installerFollowsGitHub = await github.evaluate(link => {
        const installer = document.querySelector('#installer-trigger');
        return Boolean(link.compareDocumentPosition(installer) & Node.DOCUMENT_POSITION_FOLLOWING);
    });
    assert.ok(installerFollowsGitHub, 'The installer should follow GitHub in the header');
    assert.ok(await launch.isDisabled(), 'Edge should disable installation even with WebUSB');
    assert.equal(await tooltip.getAttribute('role'), 'tooltip');
    assert.match(await tooltip.textContent(), /desktop Chrome/i);
    await tooltip.waitFor({ state: 'hidden' });
    await trigger.hover();
    await tooltip.waitFor({ state: 'visible' });
    await page.mouse.move(0, 0);
    await tooltip.waitFor({ state: 'hidden' });
    await github.focus();
    await page.keyboard.press('Tab');
    assert.ok(await trigger.evaluate(element => element === document.activeElement),
        'Tab should focus the disabled installer wrapper after GitHub');
    await tooltip.waitFor({ state: 'visible' });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth === window.innerWidth),
        'The header and visible installer tooltip should fit the 360px viewport');
    await page.setViewportSize({ width: 320, height: 740 });
    assert.ok(await tooltip.evaluate(element => {
        const { left, right } = element.getBoundingClientRect();
        return left >= 0 && right <= window.innerWidth
            && document.documentElement.scrollWidth === window.innerWidth;
    }), 'The header and installer tooltip should fit the 320px viewport');
    await page.keyboard.press('Escape');
    await tooltip.waitFor({ state: 'hidden' });
    console.log('PASS: Disabled Edge installer, tooltip, keyboard navigation and narrow header');
}

async function checkFirmwareSelect(page) {
    const select = page.getByRole('combobox', { name: 'Firmware version' });
    assert.ok(await select.isVisible(), 'The firmware selector should be visible');
    const style = () => select.evaluate(element => {
        const { appearance, backgroundImage, backgroundPositionX, backgroundSize, paddingRight, textOverflow } =
            getComputedStyle(element);
        const { left, right } = element.getBoundingClientRect();
        const controls = element.closest('.firmware-controls').getBoundingClientRect();
        return {
            appearance, backgroundImage, backgroundPositionX, backgroundSize, paddingRight, textOverflow,
            fits: left >= controls.left && right <= controls.right,
        };
    });

    const regular = await style();
    assert.equal(regular.appearance, 'none');
    assert.match(regular.backgroundImage, /^url\("data:image\/svg\+xml,/);
    assert.match(regular.backgroundPositionX, /^(right 12px|calc\(100% - 12px\))$/);
    assert.match(regular.backgroundSize, /^12px(?: auto)?$/);
    assert.equal(regular.paddingRight, '32px');
    assert.equal(regular.textOverflow, 'ellipsis');
    assert.ok(regular.fits, 'The firmware selector should fit inside its controls');

    await page.emulateMedia({ forcedColors: 'active' });
    try {
        const forced = await style();
        assert.equal(forced.appearance, 'auto', 'Forced colors should restore the native chevron');
        assert.equal(forced.backgroundImage, 'none');
        assert.ok(forced.fits, 'The firmware selector should fit in forced colors');
    } finally {
        await page.emulateMedia({ forcedColors: null });
    }
}

async function checkEmulatorControls(page, canvas) {
    const keyboard = page.locator('.toolbar summary');
    const keys = page.locator('.key-list');
    assert.ok(await page.locator('#firmware-import').isVisible());
    assert.ok(await page.locator('#nano-sd-import').isVisible());
    assert.equal(await keys.isVisible(), false);
    const panel = await canvas.boundingBox();
    const summary = await keyboard.boundingBox();
    const toolbar = await page.locator('.toolbar').boundingBox();
    const wheel = await page.locator('#wheel-hint').boundingBox();
    assert.ok(Math.abs(panel.height - panel.width * 516 / 1120) < 1,
        'The canvas should keep its native aspect ratio');
    assert.ok(Math.abs(toolbar.y - (panel.y + panel.height * 438 / 516)) < 1,
        'The toolbar should overlay the canvas footer');
    assert.ok(toolbar.y + toolbar.height >= panel.y + panel.height - 1,
        'The toolbar should cover the full footer');
    assert.ok(summary.x >= wheel.x + wheel.width && summary.y >= toolbar.y,
        'Keyboard controls should sit to the right of the wheel hint');
    if (page.viewportSize().width < 480) {
        await keyboard.tap();
    } else {
        await keyboard.press('Enter');
    }
    assert.ok(await keys.isVisible());
    const labelsAndHelp = await page.evaluate(() => {
        const wheel = document.querySelector('#wheel-hint').getBoundingClientRect();
        const summary = document.querySelector('.toolbar summary').getBoundingClientRect();
        const help = document.querySelector('.keyboard-help').getBoundingClientRect();
        return { labelsBottom: Math.max(wheel.bottom, summary.bottom), helpTop: help.top };
    });
    assert.ok(labelsAndHelp.helpTop >= labelsAndHelp.labelsBottom,
        'Expanded keyboard controls should start below both toolbar labels');
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth === window.innerWidth),
        'Expanded keyboard controls should fit the viewport');
    await keyboard.click();
    assert.equal(await keys.isVisible(), false);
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
    for (const [scenario, viewport, hasTouch, userAgent] of [
        [smoke, { width: 1280, height: 560 }, false],
        [smoke, { width: 360, height: 740 }, true],
        [(page, url) => smokeDevice(page, url, panelGeometry), { width: 1280, height: 720 }, false],
        [smokeInstallerOnEdge, { width: 360, height: 740 }, false, edgeUserAgent],
    ]) {
        const page = await browser.newPage({ viewport, hasTouch, isMobile: hasTouch, deviceScaleFactor: 1, userAgent });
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
