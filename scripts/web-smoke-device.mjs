import assert from 'node:assert/strict';

export async function smokeDevice(page, url, panelGeometry) {
    await page.addInitScript(() => {
      const log = globalThis.hidLog = { choices: [], opens: [], closes: [], requests: [], reads: [], errors: [] };

      const device = (label, productName = 'OpenDAC Live') => ({
        label,
        vendorId: 0x1209,
        productId: 1,
        productName,
        collections: [{
          usagePage: 0xff31,
          usage: 1,
          featureReports: [{ reportId: 0, items: [{ reportSize: 8, reportCount: 64 }] }],
        }],
        opened: false,
        revision: 42,
        flags: 3,
        last: null,
        inputReads: 0,
        unstablePage: 7,
        async open() { log.opens.push(this.label); this.opened = true; },
        async close() { log.closes.push(this.label); this.opened = false; },
        async sendFeatureReport(id, data) {
          if (id !== 0 || data.length !== 64 || data[0] !== 1 || !this.opened) {
            log.errors.push('Invalid feature write');
            throw new Error('Invalid feature write');
          }
          this.last = { label: this.label, op: data[1], seq: data[2] | data[3] << 8, index: data[4] };
          log.requests.push(this.last);
        },
        async receiveFeatureReport(id) {
          if (id !== 0 || !this.opened) {
            log.errors.push('Invalid feature read');
            throw new Error('Invalid feature read');
          }
          const { op, seq, index } = this.last;
          log.reads.push(this.last);
          const report = new DataView(new ArrayBuffer(80), 11, 64);
          report.setUint8(0, 1);
          report.setUint8(1, op | 0x80);
          report.setUint16(2, seq, true);
          if (op === 2 && ++this.inputReads === 1) report.setUint16(2, seq - 1, true);
          if (op === 1) {
            report.setUint32(4, this.revision, true);
            report.setUint8(8, this.flags);
          }
          if (op === 3) {
            if (index === this.unstablePage) {
              this.unstablePage = -1;
              this.revision++;
            }
            report.setUint32(4, this.revision, true);
            report.setUint8(8, index);
            for (let i = 0; i < 32; i++) report.setUint8(9 + i, index % 2 ? 0x6a : 0xd5);
          }
          return report;
        }
      });
      const wrong = device('wrong descriptor');
      wrong.collections[0].featureReports[0].items[0].reportCount = 63;
      const unrelated = device('wrong product', 'Unrelated HID');
      const first = device('first valid');
      const second = device('second valid', 'EchoLab Live');
      const hid = new EventTarget();
      hid.requestDevice = (options) => {
        log.choices.push({ activated: navigator.userActivation.isActive, options });
        if (globalThis.hidMode === 'denied') return Promise.reject(new DOMException('Denied', 'SecurityError'));
        return Promise.resolve([{ wrong, unrelated, first, second }[globalThis.hidMode]]);
      };
      Object.defineProperty(navigator, 'hid', { value: hid, configurable: true });
      globalThis.hidMode = 'denied';
      globalThis.disconnectHid = () => hid.dispatchEvent(Object.assign(new Event('disconnect'), { device: first }));
      globalThis.setAudioUnavailable = () => first.flags = 1;
    });

    await page.goto(url);
    const canvas = page.locator('canvas#opendac');
    await canvas.waitFor();
    await page.locator('#firmware-import:enabled').waitFor({ state: 'attached' });
    await page.waitForFunction(() => ['idle', 'nano'].includes(document.querySelector('#opendac').dataset.mode));
    await canvas.scrollIntoViewIfNeeded();
    const statusIs = (expected) => page.waitForFunction(
      (text) => document.querySelector('#device-status').textContent.includes(text), expected
    ).catch(async (error) => {
      const actual = await page.locator('#device-status').textContent();
      throw new Error(`Expected "${expected}", got "${actual}"`, { cause: error });
    });
    const clickScene = async (x, y) => {
      const panel = await panelGeometry(canvas);
      await page.mouse.click(panel.x + x * panel.scale, panel.y + y * panel.scale);
    };
    const connect = async () => {
      await clickScene(180, 39);
      await clickScene(200, 124);
    };
    const emulator = async () => {
      await clickScene(180, 39);
      await clickScene(200, 86);
    };
    const reads = () => page.evaluate(() => hidLog);
    await connect();
    await statusIs('Check browser permissions');
    assert.deepEqual((await reads()).opens, []);
    await emulator();

    await page.evaluate(() => { hidMode = 'wrong'; });
    await connect();
    await statusIs('Selected device is not an OpenDAC Nano');
    assert.deepEqual((await reads()).opens, []);
    assert.deepEqual((await reads()).requests, []);
    await emulator();

    await page.evaluate(() => { hidMode = 'unrelated'; });
    await connect();
    await statusIs('Selected device is not an OpenDAC Nano');
    assert.deepEqual((await reads()).opens, []);
    assert.deepEqual((await reads()).requests, []);
    await emulator();

    await page.evaluate(() => { hidMode = 'first'; });
    await connect();
    await statusIs('OpenDAC Nano connected');
    assert.equal(await canvas.getAttribute('data-mode'), 'device');
    const pages = (log, label) => log.requests.filter(r => r.label === label && r.op === 3).map(r => r.index);
    const indices = Array.from({ length: 16 }, (_, i) => i);
    assert.deepEqual(pages(await reads(), 'first valid'), [...indices.slice(0, 8), ...indices]);
    assert.deepEqual((await reads()).reads.filter(r => r.label === 'first valid' && r.op === 3).map(r => r.index),
      [...indices.slice(0, 8), ...indices]);
    const choices = (await reads()).choices;
    assert.equal(choices.length, 4);
    for (const choice of choices) {
      assert.equal(choice.activated, true);
      assert.deepEqual(choice.options, { filters: [{ vendorId: 0x1209, productId: 1, usagePage: 0xff31, usage: 1 }] });
    }

    await page.keyboard.press('Space');
    await page.waitForFunction(() => hidLog.reads.filter(r => r.op === 2).length === 2);
    const writes = (log, label) => log.requests.filter(r => r.label === label && r.op === 2).map(r => r.index);
    assert.deepEqual(writes(await reads(), 'first valid'), [4]);
    await page.evaluate(() => setAudioUnavailable());
    await statusIs('Audio unavailable');
    assert.deepEqual(pages(await reads(), 'first valid'), [...indices.slice(0, 8), ...indices]);

    await page.evaluate(() => disconnectHid());
    await statusIs('disconnected');
    await page.waitForFunction(() => hidLog.closes.includes('first valid'));
    const stopped = (await reads()).requests.length;
    await page.keyboard.press('Space');
    await page.waitForTimeout(200);
    assert.equal((await reads()).requests.length, stopped);
    await emulator();

    await page.evaluate(() => { hidMode = 'second'; });
    await connect();
    await statusIs('OpenDAC Nano connected');
    assert.deepEqual(writes(await reads(), 'second valid'), []);
    assert.deepEqual(pages(await reads(), 'second valid'), [...indices.slice(0, 8), ...indices]);
    assert.deepEqual((await reads()).errors, []);
    console.log('PASS: Mocked device HID chooser, identity rejection, OLED reads, input retry, disconnect, and legacy reconnect');
}
