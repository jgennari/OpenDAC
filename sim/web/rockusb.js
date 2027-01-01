const VENDOR_ID = 0x2207;
const PRODUCT_ID = 0x262d;
const SECTOR_BYTES = 512;
const SLOT_SECTORS = 22528;
const SECONDARY_LBA = 26624;
const MAX_SECTORS = 16;
const CHIP_INFO = Uint8Array.of(
  0x43, 0x32, 0x36, 0x32, 0, 0, 0, 0, 0x55, 0x53, 0x42, 0x43, 0, 0, 0, 0,
);
const connected = new WeakSet();

function withTimeout(operation, label, ms = 5000) {
  let timer;
  const deadline = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`Loader ${label} timed out`)), ms);
  });
  return Promise.race([operation, deadline]).finally(() => clearTimeout(timer));
}

function loaderInterface(device) {
  const matches = device.configuration?.interfaces.filter(({ alternate }) =>
    alternate.interfaceClass === 0xff &&
    alternate.interfaceSubclass === 0x06 &&
    alternate.interfaceProtocol === 0x05);
  if (matches?.length !== 1) {
    throw new Error("Expected one active Loader interface (ff/06/05)");
  }

  const { interfaceNumber, alternate } = matches[0];
  const bulk = alternate.endpoints.filter(({ type }) => type === "bulk");
  const input = bulk.filter(({ direction }) => direction === "in");
  const output = bulk.filter(({ direction }) => direction === "out");
  if (input.length !== 1 || output.length !== 1) {
    throw new Error("Expected one bulk IN and one bulk OUT Loader endpoint");
  }
  return { interfaceNumber, input: input[0].endpointNumber, output: output[0].endpointNumber };
}

function checkRange(lba, count, writable) {
  if (!Number.isInteger(count) || count < 1 || count > MAX_SECTORS) {
    throw new RangeError("Loader commands require 1 to 16 sectors");
  }
  const base = !writable && lba >= SECONDARY_LBA ? SECONDARY_LBA : 0;
  if (!Number.isInteger(lba) || lba < base || lba > base + SLOT_SECTORS - count) {
    throw new RangeError(writable ? "Write outside the primary slot" : "Read outside a Loader slot");
  }
}

export async function connectLoader() {
  const device = await navigator.usb.requestDevice({
    filters: [{ vendorId: VENDOR_ID, productId: PRODUCT_ID }],
  });

  if (device.vendorId !== VENDOR_ID || device.productId !== PRODUCT_ID ||
      device.usbVersionMajor !== 2 || device.usbVersionMinor !== 0 ||
      device.usbVersionSubminor !== 1) {
    throw new Error("Expected the HW 1.0.0 Nano Loader (2207:262d, bcdUSB 0x0201)");
  }
  if (connected.has(device) || device.opened) {
    throw new Error("Loader is already open");
  }
  connected.add(device);

  let endpoints;
  let nextTag = 0;
  let busy = false;
  let stopped = false;
  let closing;

  function closeDevice() {
    return withTimeout(device.close(), "close").then(() => connected.delete(device));
  }

  async function send(bytes, ms) {
    const result = await withTimeout(device.transferOut(endpoints.output, bytes), "bulk OUT", ms);
    if (result.status !== "ok" || result.bytesWritten !== bytes.length) {
      throw new Error("Loader bulk OUT failed or wrote a partial transfer");
    }
  }

  async function receive(length, ms) {
    const result = await withTimeout(device.transferIn(endpoints.input, length), "bulk IN", ms);
    if (result.status !== "ok" || !result.data) {
      throw new Error("Loader bulk IN failed");
    }
    return result.data;
  }

  async function command(opcode, { lba = 0, count = 0, payload, length = 0, readLength = length,
    commandLength = 6, ms } = {}) {
    const tag = nextTag = (nextTag + 1) >>> 0;
    const header = new Uint8Array(31);
    const view = new DataView(header.buffer);
    view.setUint32(0, 0x43425355, true);
    view.setUint32(4, tag, true);
    view.setUint32(8, payload?.length ?? length, true);
    header[12] = length ? 0x80 : 0;
    header[14] = commandLength;
    header[15] = opcode;
    view.setUint32(17, lba);
    view.setUint16(22, count);

    await send(header);
    let data;
    if (payload) {
      await send(payload, ms);
    } else if (length) {
      data = await receive(readLength);
      if (data.byteLength < length || data.byteLength > readLength) {
        throw new Error("Unexpected Loader data length");
      }
    }

    const status = await receive(13, ms);
    // The Loader can report nonzero residue for successful commands.
    if (status.byteLength !== 13 || status.getUint32(0, true) !== 0x53425355 ||
        status.getUint32(4, true) !== tag || status.getUint8(12) !== 0) {
      throw new Error("Invalid Loader command status (CSW)");
    }
    return data;
  }

  async function run(operation) {
    if (stopped) throw new Error("Loader transport has stopped");
    if (busy) throw new Error("A Loader command is already in progress");
    busy = true;
    try {
      return await operation();
    } catch (error) {
      stopped = true;
      throw error;
    } finally {
      busy = false;
    }
  }

  let opening;
  try {
    opening = device.open();
    await withTimeout(opening, "open");
    endpoints = loaderInterface(device);
    await withTimeout(device.claimInterface(endpoints.interfaceNumber), "claim interface");
    const chip = await command(0x1b, { length: CHIP_INFO.length });
    if (!CHIP_INFO.every((byte, i) => chip.getUint8(i) === byte)) {
      throw new Error("Unexpected Nano Loader chip information");
    }
    const flash = await command(0x1a, { length: 11, readLength: SECTOR_BYTES });
    if (flash.getUint32(0, true) !== 983040 || flash.getUint16(4, true) !== 1024 ||
        flash.getUint8(6) !== 16 || flash.getUint8(9) !== 0) {
      throw new Error("Unexpected Nano Loader flash geometry");
    }
  } catch (error) {
    // A timed-out open can still settle. Close the handle if it eventually opens.
    const cleanup = opening
      ? opening.then(closeDevice, () => connected.delete(device))
      : Promise.resolve(connected.delete(device));
    await withTimeout(cleanup, "connection cleanup").catch(() => {});
    throw error;
  }

  return Object.freeze({
    async read(lba, count) {
      checkRange(lba, count, false);
      return run(async () => {
        const data = await command(0x14, { lba, count, length: count * SECTOR_BYTES, commandLength: 10 });
        return new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
      });
    },

    async write(lba, bytes) {
      if (!(bytes instanceof Uint8Array) || bytes.length % SECTOR_BYTES !== 0) {
        throw new TypeError("Loader writes require a Uint8Array of whole sectors");
      }
      const count = bytes.length / SECTOR_BYTES;
      checkRange(lba, count, true);
      // Copy before sending the CBW so subsequent caller mutations cannot affect the data phase.
      return run(() => command(0x15, {
        lba, count, payload: new Uint8Array(bytes), commandLength: 10, ms: 20000,
      }));
    },

    async reset() {
      await run(async () => {
        stopped = true;
        await command(0xff, { ms: 2000 });
      });
    },

    async close() {
      if (busy) throw new Error("A Loader command is already in progress");
      stopped = true;
      closing ??= closeDevice();
      await closing;
    },
  });
}
