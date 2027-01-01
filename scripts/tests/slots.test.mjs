import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { prepare } from "../../sim/web/slots.js";

const SECTOR_BYTES = 512;
const CHUNK_SECTORS = 16;
const CHUNK_BYTES = CHUNK_SECTORS * SECTOR_BYTES;
const SLOT_BYTES = 0xb00000;
const SECONDARY = 26624;
const SLOT_CHUNKS = SLOT_BYTES / CHUNK_BYTES;
const STOCK_SHA256 = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45";

const stock = Buffer.alloc(SLOT_BYTES, 0x12);
const release = Buffer.from(stock);
release.fill(0x34, 0, 3 * CHUNK_BYTES);
const savedBackup = Buffer.concat([stock, stock]);
const fixtureDigest = createHash("sha256").update(stock).digest("hex");

function recognizeStockFixture(t) {
  const subtle = globalThis.crypto.subtle;
  const digest = subtle.digest.bind(subtle);
  t.mock.method(subtle, "digest", async (algorithm, bytes) => {
    const actual = await digest(algorithm, bytes);
    if (Buffer.from(actual).toString("hex") === fixtureDigest) {
      return Uint8Array.from(Buffer.from(STOCK_SHA256, "hex")).buffer;
    }
    return actual;
  });
}

function mockLoader(initial = stock, secondary = stock) {
  const primary = Buffer.from(initial);
  const fallback = Buffer.from(secondary);
  const writes = [];
  let reads = 0;
  let active = false;

  const loader = {
    primary,
    fallback,
    writes,
    get reads() { return reads; },
    async read(lba, count) {
      assert.equal(active, false, "Loader calls must be sequential");
      active = true;
      try {
        assert.equal(count, CHUNK_SECTORS);
        assert.equal(lba % CHUNK_SECTORS, 0);
        const slot = lba >= SECONDARY ? fallback : primary;
        const offset = (lba >= SECONDARY ? lba - SECONDARY : lba) * SECTOR_BYTES;
        assert.ok(offset >= 0 && offset + CHUNK_BYTES <= SLOT_BYTES);
        reads += 1;
        loader.beforeRead?.(lba, reads);
        await Promise.resolve();
        return Buffer.from(slot.subarray(offset, offset + CHUNK_BYTES));
      } finally {
        active = false;
      }
    },
    async write(lba, bytes) {
      assert.equal(active, false, "Loader calls must be sequential");
      active = true;
      try {
        assert.equal(lba % CHUNK_SECTORS, 0);
        assert.equal(bytes.length, CHUNK_BYTES);
        const offset = lba * SECTOR_BYTES;
        assert.ok(offset >= 0 && offset + CHUNK_BYTES <= SLOT_BYTES, "Primary-only write");
        writes.push({ lba, firstByte: bytes[0] });
        await Promise.resolve();
        loader.beforeWrite?.(lba);
        primary.set(bytes, offset);
        loader.afterWrite?.(lba);
      } finally {
        active = false;
      }
    },
  };
  return loader;
}

test("installs from double-read stock, then restores from the saved stock pair", async t => {
  recognizeStockFixture(t);
  const loader = mockLoader();
  const input = Buffer.from(release);
  let fraction = 0;
  const transaction = await prepare(loader, input, (label, progress) => {
    assert.ok(label.length > 0);
    assert.ok(progress >= fraction && progress <= 1);
    fraction = progress;
  });
  assert.equal(transaction.state, "stock");
  assert.equal(fraction, 1);
  assert.equal(loader.reads, 4 * SLOT_CHUNKS);
  assert.deepEqual(loader.writes, []);
  const downloaded = Buffer.from(transaction.backup);
  assert.ok(downloaded.equals(savedBackup));

  // The caller may reuse its buffers while the prepared transaction is pending.
  transaction.backup.fill(0);
  input.fill(0);
  fraction = 0;
  const applying = transaction.apply(downloaded);
  await assert.rejects(transaction.apply(downloaded), /already been used/);
  await assert.rejects(prepare(loader, release), /already in progress/);
  await applying;
  assert.equal(fraction, 1);
  assert.ok(loader.primary.equals(release));
  assert.ok(loader.fallback.equals(stock));
  assert.deepEqual(loader.writes, [
    { lba: 0, firstByte: 0xff },
    { lba: 16, firstByte: 0x34 },
    { lba: 32, firstByte: 0x34 },
    { lba: 0, firstByte: 0x34 },
  ]);

  const installed = await prepare(loader, release);
  assert.equal(installed.state, "installed");
  assert.ok(Buffer.from(installed.backup).equals(Buffer.concat([release, stock])));
  await installed.apply(downloaded);
  assert.ok(loader.primary.equals(stock));
  assert.ok(loader.fallback.equals(stock));
  assert.deepEqual(loader.writes.slice(4), [
    { lba: 0, firstByte: 0xff },
    { lba: 16, firstByte: 0x12 },
    { lba: 32, firstByte: 0x12 },
    { lba: 0, firstByte: 0x12 },
  ]);
});

test("requires the exact stock pair before any write for both operations", async t => {
  recognizeStockFixture(t);
  for (const initial of [stock, release]) {
    const loader = mockLoader(initial);
    const transaction = await prepare(loader, release);
    const wrongBackup = Buffer.from(transaction.backup);
    wrongBackup[0] ^= 1;
    await assert.rejects(transaction.apply(wrongBackup), /saved backup/i);
    await assert.rejects(transaction.apply(savedBackup), /already been used/);
    assert.deepEqual(loader.writes, []);
  }
});

test("rejects unknown secondary, primary and interrupted chunk contents", async t => {
  recognizeStockFixture(t);
  const mutated = Buffer.from(stock);
  mutated[CHUNK_BYTES] ^= 1;
  const wrongSecondary = mockLoader(mutated, mutated);
  await assert.rejects(prepare(wrongSecondary, release), /Secondary slot does not match known stock/);
  const unknownPrimary = mockLoader(mutated);
  await assert.rejects(prepare(unknownPrimary, release), /Unrecognized primary/);
  mutated.fill(0xff, 0, CHUNK_BYTES);
  const tornBody = mockLoader(mutated);
  await assert.rejects(prepare(tornBody, release), /Unrecognized interrupted slot chunk/);
  for (const loader of [wrongSecondary, unknownPrimary, tornBody]) {
    assert.deepEqual(loader.writes, []);
  }
});

test("rejects changes between snapshot reads and before apply", async t => {
  recognizeStockFixture(t);
  const unstable = mockLoader();
  unstable.beforeRead = (lba, reads) => {
    if (lba === 0 && reads === 2 * SLOT_CHUNKS + 1) unstable.primary[0] ^= 1;
  };
  await assert.rejects(prepare(unstable, release), /Verify primary snapshot mismatch/);
  assert.deepEqual(unstable.writes, []);

  const loader = mockLoader();
  const transaction = await prepare(loader, release);
  loader.fallback[SLOT_BYTES - 1] ^= 1;
  await assert.rejects(transaction.apply(savedBackup), /Recheck secondary preimage mismatch/);
  assert.deepEqual(loader.writes, []);
});

test("a failed body write stops immediately and a new session can restore the interrupted primary", async t => {
  recognizeStockFixture(t);
  const loader = mockLoader();
  const transaction = await prepare(loader, release);
  loader.beforeWrite = lba => {
    if (lba === 32) throw new Error("Injected write failure");
  };
  await assert.rejects(transaction.apply(savedBackup), /Injected write failure/);
  assert.deepEqual(loader.writes.map(write => write.lba), [0, 16, 32]);
  assert.ok(loader.primary.subarray(0, CHUNK_BYTES).every(byte => byte === 0xff));
  await assert.rejects(transaction.apply(savedBackup), /already been used/);

  const recovery = await prepare(loader, release);
  assert.equal(recovery.state, "interrupted");
  await recovery.apply(savedBackup);
  assert.deepEqual(loader.writes.slice(3), [
    { lba: 16, firstByte: 0x12 },
    { lba: 0, firstByte: 0x12 },
  ]);
  assert.ok(loader.primary.equals(stock));
  assert.ok(loader.fallback.equals(stock));
});

test("a wrong chunk readback stops before publishing and final verification catches secondary changes", async t => {
  recognizeStockFixture(t);
  const corrupted = mockLoader();
  corrupted.afterWrite = lba => {
    if (lba === 16) corrupted.primary[CHUNK_BYTES] ^= 1;
  };
  const transaction = await prepare(corrupted, release);
  await assert.rejects(transaction.apply(savedBackup), /Primary body readback mismatch/);
  assert.deepEqual(corrupted.writes.map(write => write.lba), [0, 16]);

  const changedSecondary = mockLoader();
  changedSecondary.afterWrite = lba => {
    if (lba === 0 && changedSecondary.writes.length === 4) {
      changedSecondary.fallback[SLOT_BYTES - 1] ^= 1;
    }
  };
  const finalCheck = await prepare(changedSecondary, release);
  await assert.rejects(finalCheck.apply(savedBackup), /Verify final secondary slot mismatch/);
  assert.equal(changedSecondary.writes.length, 4);
});
