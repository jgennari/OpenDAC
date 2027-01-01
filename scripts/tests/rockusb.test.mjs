import assert from "node:assert/strict";
import { test } from "node:test";
import { connectLoader } from "../../sim/web/rockusb.js";

const bytes = (hex) => Uint8Array.from(Buffer.from(hex.replaceAll(" ", ""), "hex"));
const chip = "43323632000000005553424300000000";
const flash = "00000f00 0004 10 00 00 00 00";
const chipCBW = "55534243 01000000 10000000 800006 1b000000000000000000000000000000";
const flashCBW = "55534243 02000000 0b000000 800006 1a000000000000000000000000000000";
const readCBW = "55534243 03000000 00020000 80000a 14000000000000000100000000000000";
const writeCBW = "55534243 03000000 00200000 00000a 1500000057f000001000000000000000";
const resetCBW = "55534243 03000000 00000000 000006 ff000000000000000000000000000000";
const csw = (tag) => `55534253 0${tag}000000 00000010 00`;

function input(payload) {
  const data = typeof payload === "string" ? bytes(payload) : payload;
  // Exercise WebUSB DataViews that cover only part of the underlying buffer.
  const buffer = new Uint8Array(data.length + 8);
  buffer.set(data, 3);
  return { status: "ok", data: new DataView(buffer.buffer, 3, data.length) };
}

function validatedSteps(flashResponse = flash) {
  return [
    ["out", chipCBW], ["in", 16, input(chip)], ["in", 13, input(csw(1))],
    ["out", flashCBW], ["in", 512, input(flashResponse)], ["in", 13, input(csw(2))],
  ];
}

function mockLoader(t, steps = []) {
  const calls = [];
  const alternate = {
    interfaceClass: 255,
    interfaceSubclass: 6,
    interfaceProtocol: 5,
    endpoints: [
      { type: "interrupt", direction: "in", endpointNumber: 1 },
      { type: "bulk", direction: "out", endpointNumber: 2 },
      { type: "bulk", direction: "in", endpointNumber: 3 },
    ],
  };
  const device = {
    vendorId: 0x2207,
    productId: 0x262d,
    usbVersionMajor: 2,
    usbVersionMinor: 0,
    usbVersionSubminor: 1,
    opened: false,
    configuration: { interfaces: [{ interfaceNumber: 4, alternate }] },
    async open() {
      calls.push("open");
      this.opened = true;
    },
    async claimInterface(number) {
      assert.equal(number, 4);
      calls.push("claim");
    },
    async close() {
      calls.push("close");
      this.opened = false;
    },
    async transferOut(endpoint, payload) {
      calls.push("out");
      assert.equal(endpoint, 2);
      assert.equal(steps[0]?.[0], "out");
      const [, expected, result] = steps.shift();
      assert.deepEqual(payload, typeof expected === "string" ? bytes(expected) : expected);
      return typeof result === "function" ? result() :
        result ?? { status: "ok", bytesWritten: payload.length };
    },
    async transferIn(endpoint, length) {
      calls.push("in");
      assert.equal(endpoint, 3);
      assert.equal(steps[0]?.[0], "in");
      const [, expected, result] = steps.shift();
      assert.equal(length, expected);
      return typeof result === "function" ? result() : result;
    },
  };
  Object.defineProperty(navigator, "usb", {
    configurable: true,
    value: {
      async requestDevice(options) {
        calls.push("request");
        assert.deepEqual(options, { filters: [{ vendorId: 0x2207, productId: 0x262d }] });
        return device;
      },
    },
  });
  t.after(() => delete navigator.usb);
  return { device, alternate, calls, steps };
}

test("requests immediately, validates the Loader and reads the first and last sectors of both slots", async (t) => {
  const data = new Uint8Array(512).fill(0x72);
  const steps = validatedSteps(bytes(flash.padEnd(flash.length + 2 * (512 - 11), "0")));
  steps.push(["out", readCBW], ["in", 512, input(data)], ["in", 13, input(csw(3))]);
  for (const [tag, address] of [[4, "000057ff"], [5, "00006800"], [6, "0000bfff"]]) {
    steps.push(
      ["out", `55534243 0${tag}000000 00020000 80000a 1400${address}00000100000000000000`],
      ["in", 512, input(data)], ["in", 13, input(csw(tag))],
    );
  }
  const fullRead = new Uint8Array(8192).fill(0x2e);
  steps.push(
    ["out", "55534243 07000000 00200000 80000a 14000000680000001000000000000000"],
    ["in", 8192, input(fullRead)], ["in", 13, input(csw(7))],
  );
  const { calls } = mockLoader(t, steps);
  const connecting = connectLoader();
  assert.deepEqual(calls, ["request"]);
  const loader = await connecting;
  assert.deepEqual(Object.keys(loader), ["read", "write", "reset", "close"]);
  for (const lba of [0, 22527, 26624, 49151]) {
    assert.deepEqual(await loader.read(lba, 1), data);
  }
  assert.deepEqual(await loader.read(26624, 16), fullRead);
  assert.equal(steps.length, 0);
  await loader.close();
  await loader.close();
  assert.equal(calls.filter((call) => call === "close").length, 1);
  await assert.rejects(loader.read(0, 1), /stopped/);
});

test("writes at most 16 whole sectors in the primary slot and snapshots the payload", async (t) => {
  const payload = new Uint8Array(8192).fill(0x35);
  const steps = [
    ...validatedSteps(),
    ["out", writeCBW], ["out", payload.slice()], ["in", 13, input(csw(3))],
  ];
  const { calls } = mockLoader(t, steps);
  const loader = await connectLoader();
  const before = calls.length;
  for (const [lba, count] of [
    [-1, 1], [22527, 2], [22528, 1], [26623, 1], [49151, 2], [49152, 1],
    [0, 0], [0, 17], [0, 1.5], [NaN, 1], [0.5, 1], ["0", 1],
  ]) {
    await assert.rejects(loader.read(lba, count), RangeError);
  }
  for (const [lba, data] of [
    [26624, new Uint8Array(512)], [22513, payload], [-1, payload],
    [0, new Uint8Array(8193)], [0, new Uint8Array(8704)], [0, new Uint8Array()],
    [0, new ArrayBuffer(512)], [0, new Uint16Array(256)],
  ]) {
    await assert.rejects(loader.write(lba, data), /primary|whole sectors|1 to 16/);
  }
  assert.equal(calls.length, before);
  const writing = loader.write(22512, payload);
  payload.fill(0xff);
  await writing;
  assert.equal(steps.length, 0);
  await loader.close();
});

test("rejects descriptor mismatches before sending probes", async (t) => {
  for (const [field, value] of [
    ["vendorId", 0], ["productId", 0], ["usbVersionMajor", 3],
    ["usbVersionMinor", 1], ["usbVersionSubminor", 0], ["usbVersionSubminor", 3],
  ]) {
    await t.test(field + "=" + value, async (t) => {
      const { device, calls } = mockLoader(t);
      device[field] = value;
      await assert.rejects(connectLoader(), /HW 1.0.0/);
      assert.deepEqual(calls, ["request"]);
    });
  }
  for (const [name, change] of [
    ["inactive configuration", ({ device }) => { device.configuration = null; }],
    ["inactive matching alternate", ({ device, alternate }) => {
      const iface = device.configuration.interfaces[0];
      iface.alternates = [alternate];
      iface.alternate = { ...alternate, interfaceProtocol: 0x50 };
    }],
    ["wrong class", ({ alternate }) => { alternate.interfaceClass = 8; }],
    ["wrong subclass", ({ alternate }) => { alternate.interfaceSubclass = 5; }],
    ["non-bulk OUT", ({ alternate }) => { alternate.endpoints[1].type = "interrupt"; }],
    ["non-bulk IN", ({ alternate }) => { alternate.endpoints[2].type = "interrupt"; }],
    ["ambiguous bulk IN", ({ alternate }) => {
      alternate.endpoints.push({ type: "bulk", direction: "in", endpointNumber: 5 });
    }],
  ]) {
    await t.test(name, async (t) => {
      const mock = mockLoader(t);
      change(mock);
      await assert.rejects(connectLoader(), /interface|endpoint/);
      assert.deepEqual(mock.calls, ["request", "open", "close"]);
    });
  }
});

test("connection failures stop before the first command", async (t) => {
  await t.test("chooser rejection", async (t) => {
    const { calls } = mockLoader(t);
    t.mock.method(navigator.usb, "requestDevice", async () => {
      throw new DOMException("No device selected", "NotFoundError");
    });
    await assert.rejects(connectLoader(), { name: "NotFoundError" });
    assert.deepEqual(calls, []);
  });

  await t.test("claim rejection closes the handle", async (t) => {
    const { calls, device } = mockLoader(t);
    t.mock.method(device, "claimInterface", async () => {
      throw new Error("claim failed");
    });
    await assert.rejects(connectLoader(), /claim failed/);
    assert.deepEqual(calls, ["request", "open", "close"]);
    assert.equal(device.opened, false);
  });
});

test("validates all chip bytes and the reported flash geometry", async (t) => {
  for (const [name, reply, expected] of [
    ["chip ID", "43323633" + chip.slice(8), /chip/],
    ["chip suffix", chip.slice(0, -2) + "01", /chip/],
    ["short chip", chip.slice(0, -2), /length/],
  ]) {
    await t.test(name, async (t) => {
      const steps = [["out", chipCBW], ["in", 16, input(reply)]];
      if (reply.length === chip.length) steps.push(["in", 13, input(csw(1))]);
      const { calls } = mockLoader(t, steps);
      await assert.rejects(connectLoader(), expected);
      assert.equal(calls.at(-1), "close");
      assert.equal(steps.length, 0);
    });
  }
  for (const [name, offset] of [["capacity", 2], ["block", 5], ["page", 6], ["manufacturer", 9]]) {
    await t.test(name, async (t) => {
      const changed = bytes(flash);
      changed[offset] ^= 1;
      const { calls, steps } = mockLoader(t, validatedSteps(changed));
      await assert.rejects(connectLoader(), /geometry/);
      assert.equal(calls.at(-1), "close");
      assert.equal(steps.length, 0);
    });
  }
  for (const length of [10, 513]) {
    await t.test(`flash response length ${length}`, async (t) => {
      const steps = validatedSteps(new Uint8Array(length)).slice(0, -1);
      const { calls } = mockLoader(t, steps);
      await assert.rejects(connectLoader(), /length/);
      assert.equal(calls.at(-1), "close");
      assert.equal(steps.length, 0);
    });
  }
});

test("stops on any failed data or status phase without sending another command", async (t) => {
  const data = ["in", 512, input(new Uint8Array(512))];
  for (const [name, result, expected] of [
    ["short CBW", [["out", readCBW, { status: "ok", bytesWritten: 30 }]], /bulk OUT/],
    ["stalled CBW", [["out", readCBW, { status: "stall", bytesWritten: 31 }]], /bulk OUT/],
    ["rejected CBW", [["out", readCBW, () => Promise.reject(new Error("disconnect"))]], /disconnect/],
    ["stalled data", [["out", readCBW], ["in", 512, { status: "stall" }]], /bulk IN/],
    ["missing data", [["out", readCBW], ["in", 512, { status: "ok" }]], /bulk IN/],
    ["short data", [["out", readCBW], ["in", 512, input(new Uint8Array(511))]], /length/],
    ["long data", [["out", readCBW], ["in", 512, input(new Uint8Array(513))]], /length/],
    ["short CSW", [["out", readCBW], data, ["in", 13, input(csw(3).slice(0, -2))]], /CSW/],
    ["long CSW", [["out", readCBW], data, ["in", 13, input(csw(3) + "00")]], /CSW/],
    ["bad signature", [["out", readCBW], data, ["in", 13, input("55534243" + csw(3).slice(8))]], /CSW/],
    ["wrong tag", [["out", readCBW], data, ["in", 13, input(csw(2))]], /CSW/],
    ["failed status", [["out", readCBW], data, ["in", 13, input(csw(3).slice(0, -2) + "01")]], /CSW/],
  ]) {
    await t.test(name, async (t) => {
      const { calls, steps } = mockLoader(t, [...validatedSteps(), ...result]);
      const loader = await connectLoader();
      await assert.rejects(loader.read(0, 1), expected);
      assert.equal(steps.length, 0);
      const before = calls.length;
      await assert.rejects(loader.read(0, 1), /stopped/);
      await assert.rejects(loader.write(0, new Uint8Array(512)), /stopped/);
      await assert.rejects(loader.reset(), /stopped/);
      assert.equal(calls.length, before);
      await loader.close();
    });
  }
});

test("stops after a partial write payload", async (t) => {
  const payload = new Uint8Array(8192);
  const { steps } = mockLoader(t, [
    ...validatedSteps(), ["out", writeCBW], ["out", payload, { status: "ok", bytesWritten: 4096 }],
  ]);
  const loader = await connectLoader();
  await assert.rejects(loader.write(22512, payload), /bulk OUT/);
  await assert.rejects(loader.reset(), /stopped/);
  assert.equal(steps.length, 0);
  await loader.close();
});

test("rejects concurrent commands and times out a pending transfer", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const pending = Promise.withResolvers();
  const { steps, calls } = mockLoader(t, [
    ...validatedSteps(), ["out", readCBW], ["in", 512, () => pending.promise],
  ]);
  const loader = await connectLoader();
  const reading = loader.read(0, 1);
  await assert.rejects(loader.read(0, 1), /in progress/);
  await assert.rejects(loader.write(0, new Uint8Array(512)), /in progress/);
  await assert.rejects(loader.reset(), /in progress/);
  await assert.rejects(loader.close(), /in progress/);
  await assert.rejects(connectLoader(), /already open/);
  assert.equal(steps.length, 0);
  const failed = assert.rejects(reading, /bulk IN timed out/);
  t.mock.timers.tick(5000);
  await failed;
  const before = calls.length;
  pending.resolve(input(new Uint8Array(512)));
  await assert.rejects(loader.read(0, 1), /stopped/);
  await assert.rejects(loader.reset(), /stopped/);
  assert.equal(calls.length, before);
  await loader.close();
});

test("reset sends one command, checks its CSW and stops even if the Loader disconnects", async (t) => {
  for (const acknowledge of [true, false]) {
    await t.test(acknowledge ? "acknowledged" : "disconnected", async (t) => {
      const result = acknowledge ? input(csw(3)) : () => Promise.reject(new Error("disconnect"));
      const { calls, steps } = mockLoader(t, [...validatedSteps(), ["out", resetCBW], ["in", 13, result]]);
      const loader = await connectLoader();
      if (acknowledge) await loader.reset();
      else await assert.rejects(loader.reset(), /disconnect/);
      const before = calls.length;
      await assert.rejects(loader.reset(), /stopped/);
      await assert.rejects(loader.read(0, 1), /stopped/);
      assert.equal(calls.length, before);
      assert.equal(steps.length, 0);
      await loader.close();
    });
  }
});
