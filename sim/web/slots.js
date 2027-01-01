const PRIMARY = 0;
const SECONDARY = 26624;
const SECTOR_BYTES = 512;
const CHUNK_SECTORS = 16;
const CHUNK_BYTES = CHUNK_SECTORS * SECTOR_BYTES;
const SLOT_BYTES = 0xb00000;
const SLOT_CHUNKS = SLOT_BYTES / CHUNK_BYTES;
const STOCK_SHA256 = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45";
const ERASED_HEADER = new Uint8Array(CHUNK_BYTES).fill(0xff);
const busyLoaders = new WeakSet();

function equal(left, right) {
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index++) {
    if (left[index] !== right[index]) return false;
  }
  return true;
}

function chunk(image, offset) {
  return image.subarray(offset, offset + CHUNK_BYTES);
}

async function withLoader(loader, operation) {
  if (busyLoaders.has(loader)) throw new Error("Slot transaction already in progress");
  busyLoaders.add(loader);
  try {
    return await operation();
  } finally {
    busyLoaders.delete(loader);
  }
}

async function readChunk(loader, lba) {
  const bytes = await loader.read(lba, CHUNK_SECTORS);
  if (!(bytes instanceof Uint8Array) || bytes.length !== CHUNK_BYTES) {
    throw new Error(`Invalid slot read at LBA ${lba}`);
  }
  return bytes;
}

async function expectChunk(loader, lba, expected, label) {
  if (!equal(await readChunk(loader, lba), expected)) {
    throw new Error(`${label} mismatch at LBA ${lba}`);
  }
}

async function readSlot(loader, base, image, report, label, verify = false) {
  for (let offset = 0; offset < SLOT_BYTES; offset += CHUNK_BYTES) {
    const lba = base + offset / SECTOR_BYTES;
    if (verify) {
      await expectChunk(loader, lba, chunk(image, offset), label);
    } else {
      image.set(await readChunk(loader, lba), offset);
    }
    report(label);
  }
}

function reporter(progress, total) {
  let completed = 0;
  return label => progress(label, ++completed / total);
}

async function classify(primary, stock, release) {
  const digest = new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256", stock));
  const hex = Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
  if (hex !== STOCK_SHA256) throw new Error("Secondary slot does not match known stock");
  if (equal(stock, release)) throw new Error("Release image matches stock");

  if (equal(primary, stock)) return "stock";
  if (equal(primary, release)) return "installed";
  if (equal(chunk(primary, 0), ERASED_HEADER)) {
    for (let offset = CHUNK_BYTES; offset < SLOT_BYTES; offset += CHUNK_BYTES) {
      const bytes = chunk(primary, offset);
      if (!equal(bytes, chunk(stock, offset)) && !equal(bytes, chunk(release, offset))) {
        throw new Error(`Unrecognized interrupted slot chunk at LBA ${offset / SECTOR_BYTES}`);
      }
    }
    return "interrupted";
  }
  throw new Error("Unrecognized primary slot");
}

async function replaceChunk(loader, lba, expected, desired, label) {
  await expectChunk(loader, lba, expected, "Primary preimage");
  if (equal(expected, desired)) return;
  await loader.write(lba, new Uint8Array(desired));
  await expectChunk(loader, lba, desired, label);
}

async function writePrimary(loader, primary, desired, report) {
  await replaceChunk(loader, PRIMARY, chunk(primary, 0), ERASED_HEADER, "Invalidated header");
  report("Invalidate primary header");

  for (let offset = CHUNK_BYTES; offset < SLOT_BYTES; offset += CHUNK_BYTES) {
    const lba = PRIMARY + offset / SECTOR_BYTES;
    await replaceChunk(loader, lba, chunk(primary, offset), chunk(desired, offset), "Primary body readback");
    report("Write primary body");
  }

  await replaceChunk(loader, PRIMARY, ERASED_HEADER, chunk(desired, 0), "Published header");
  report("Publish primary header");
}

// The caller validates the release and owns the loader connection. The returned
// backup is the device snapshot. Apply always requires the original stock pair.
export async function prepare(loader, releaseBytes, progress = () => {}) {
  if (!(releaseBytes instanceof Uint8Array) || releaseBytes.length !== SLOT_BYTES) {
    throw new Error("Expected an 11 MiB release slot");
  }
  const release = new Uint8Array(releaseBytes);
  if (equal(chunk(release, 0), ERASED_HEADER)) throw new Error("Release header is erased");

  return withLoader(loader, async () => {
    const backup = new Uint8Array(2 * SLOT_BYTES);
    const primary = backup.subarray(0, SLOT_BYTES);
    const stock = backup.subarray(SLOT_BYTES);
    const report = reporter(progress, 4 * SLOT_CHUNKS + 1);
    await readSlot(loader, PRIMARY, primary, report, "Read primary slot");
    await readSlot(loader, SECONDARY, stock, report, "Read secondary slot");
    await readSlot(loader, PRIMARY, primary, report, "Verify primary snapshot", true);
    await readSlot(loader, SECONDARY, stock, report, "Verify secondary snapshot", true);
    const state = await classify(primary, stock, release);
    report("Slot snapshots verified");

    let used = false;
    async function apply(savedBackupBytes) {
      if (used) throw new Error("Slot transaction has already been used");
      used = true;
      if (!(savedBackupBytes instanceof Uint8Array) || savedBackupBytes.length !== backup.length ||
          !equal(savedBackupBytes.subarray(0, SLOT_BYTES), stock) ||
          !equal(savedBackupBytes.subarray(SLOT_BYTES), stock)) {
        throw new Error("Saved backup must match both original stock slots");
      }

      return withLoader(loader, async () => {
        const advance = reporter(progress, 5 * SLOT_CHUNKS + 1);
        await readSlot(loader, PRIMARY, primary, advance, "Recheck primary preimage", true);
        await readSlot(loader, SECONDARY, stock, advance, "Recheck secondary preimage", true);
        const desired = state === "stock" ? release : stock;
        await writePrimary(loader, primary, desired, advance);
        await readSlot(loader, PRIMARY, desired, advance, "Verify final primary slot", true);
        await readSlot(loader, SECONDARY, stock, advance, "Verify final secondary slot", true);
      });
    }

    return { state, backup: backup.slice(), apply };
  });
}
