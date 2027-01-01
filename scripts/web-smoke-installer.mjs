import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';

// Browser-only fake USB endpoint. Never grant browser access to real hardware.
function fakeLoader() {
    let header, sent;
    const disk = new Uint8Array((26624 + 22528) * 512);
    const device = {
        vendorId: 0x2207, productId: 0x262d, usbVersionMajor: 2, usbVersionMinor: 0, usbVersionSubminor: 1,
        opened: false, configuration: { interfaces: [{ interfaceNumber: 0, alternate: {
            interfaceClass: 255, interfaceSubclass: 6, interfaceProtocol: 5,
            endpoints: ['in', 'out'].map(direction => ({ direction, type: 'bulk', endpointNumber: 1 })),
        } }] },
        async open() { this.opened = true; },
        async claimInterface() {},
        async close() { this.opened = false; },
        async transferOut(endpoint, bytes) {
            if (!header) {
                if (bytes.length !== 31) throw Error('bad CBW');
                header = new DataView(bytes.slice().buffer);
                sent = false;
                if (header.getUint8(15) === 255) window.resets++;
            } else {
                const start = header.getUint32(17);
                if (header.getUint8(15) !== 21 || bytes.length !== 8192 || start + 16 > 22528)
                    throw Error('unexpected write');
                window.writes++;
                disk.set(bytes, start * 512);
            }
            return { status: 'ok', bytesWritten: bytes.length };
        },
        async transferIn(endpoint, length) {
            let bytes;
            const op = header.getUint8(15);
            if (length === 13) {
                bytes = new Uint8Array(13);
                bytes.set([85, 83, 66, 83]);
                bytes.set(new Uint8Array(header.buffer, 4, 4), 4);
                header = undefined;
            } else if (sent) throw Error('missing CSW');
            else if (op === 27) bytes = Uint8Array.of(67, 50, 54, 50, 0, 0, 0, 0, 85, 83, 66, 67, 0, 0, 0, 0);
            else if (op === 26) bytes = Uint8Array.of(0, 0, 15, 0, 0, 4, 16, 0, 0, 0, 0);
            else if (op === 20) {
                const start = header.getUint32(17) * 512;
                bytes = disk.slice(start, start + length);
            } else throw Error('unknown command');
            sent = true;
            return { status: 'ok', data: new DataView(bytes.buffer) };
        },
    };
    window.writes = window.resets = 0;
    window.testDisk = disk;
    Object.defineProperty(navigator, 'usb', { value: {
        async requestDevice() { return device; },
    } });
}

export async function smokeInstaller(browser, url, build) {
    const page = await browser.newPage({ viewport: { width: 1100, height: 700 } });
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    const slotBytes = 11 * 1024 * 1024;
    const sha = data => createHash('sha256').update(data).digest('hex');
    const blank = Buffer.alloc(slotBytes);
    const blankHash = sha(blank);
    const current = await readFile(new URL('firmware/player.bin', build));
    // Only the intercepted response in this isolated test trusts blank fixture slots.
    // The shipped module contains no test mode and the release payload is unchanged.
    await page.route('**/slots.js', async route => {
        const source = await readFile(new URL('slots.js', build), 'utf8');
        const body = source.replace('20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45', blankHash);
        assert.notEqual(body, source);
        await route.fulfill({ contentType: 'text/javascript', body });
    });
    await page.addInitScript(fakeLoader);
    const id = name => page.locator('#installer-' + name);
    const hashes = () => page.evaluate(async size => {
        const result = [];
        for (const start of [0, 26624 * 512]) {
            const digest = await crypto.subtle.digest('SHA-256', window.testDisk.slice(start, start + size));
            result.push(Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join(''));
        }
        return result;
    }, slotBytes);
    try {
        await page.goto(url);
        let backup;
        for (const restoring of [false, true]) {
            await id('launch').click();
            await id('connect').click();
            await id('backup').waitFor();
            assert.ok(await id('apply').isDisabled());
            if (!restoring) {
                const download = page.waitForEvent('download');
                await id('download').click();
                backup = await (await download).path();
                const bytes = await readFile(backup);
                assert.equal(bytes.length, 2 * slotBytes);
                assert.equal(bytes.some(byte => byte !== 0), false);
                assert.equal(await page.evaluate(() => window.writes), 0);
            }
            await id('file').setInputFiles(backup);
            await id('confirm-hardware').check();
            assert.ok(await id('apply').isDisabled());
            await id('confirm-risk').check();
            assert.match(await id('apply').innerText(), restoring ? /restore/i : /install/i);
            await id('apply').click();
            await id('boot').waitFor();
            assert.deepEqual(await hashes(), [restoring ? blankHash : sha(current), blankHash]);
            assert.equal(await page.evaluate(() => window.resets), Number(restoring));
            await id('restart').click();
            await page.waitForFunction(count => window.resets === count, Number(restoring) + 1);
            await id('close').click();
        }
        assert.deepEqual(errors, []);
        console.log('PASS: WebUSB mock verified backup, primary install, restore and secondary preservation');
    } catch (error) {
        throw new Error([error.message, await id('error').textContent(), ...errors].join('\n'));
    } finally {
        await page.close();
    }
}
