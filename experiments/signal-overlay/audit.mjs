import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const playback = process.argv[4] === "--playback";
const [elf, binary] = process.argv.slice(2, 4).map((path) => readFileSync(path));
const u16 = (offset) => elf.readUInt16LE(offset);
const u32 = (offset) => elf.readUInt32LE(offset);
const base = playback ? 0x03040000 : 0x03018000;
const limit = (playback ? 32 : 16) * 1024;
// Baseline from native_readahead_uses_only_its_share_of_the_reserve.
if (!playback) assert(base >= 0x0301798c && base + limit <= 0x0301f3fc, "window must fit the PCM reserve");
assert.equal(elf.subarray(0, 7).toString("hex"), "7f454c46010101");
assert.equal(u16(16), 2, "must be an executable ELF");
assert.equal(u16(18), 40, "must be ARM");
assert.equal(u16(42), 32, "unexpected program header size");
assert.equal(u16(44), 1, "expected one segment");
const program = u32(28);
assert.equal(u32(program), 1, "expected PT_LOAD");
assert.equal(u32(program + 8), base, "execution address");
assert.equal(u32(program + 12), base, "load address");
assert.equal(u32(program + 16), binary.length, "file span");
assert.equal(u32(program + 20), binary.length, "memory span");
assert.equal(u32(program + 24), 5, "segment must be read/execute");
assert(binary.length >= 34 && binary.length <= limit);
const payload = u32(program + 4);
assert.deepEqual(elf.subarray(payload, payload + binary.length), binary);
assert.equal(u32(24), base + binary.readUInt32LE(16), "ELF entry must match descriptor");

assert.equal(u16(46), 40, "unexpected section header size");
const sections = Array.from({ length: u16(48) }, (_, i) => u32(32) + 40 * i);
const allocated = sections.filter((section) => (u32(section + 8) & 2) !== 0);
assert.equal(allocated.length, 1, "unexpected allocated sections");
const [section] = allocated;
assert.equal(u32(section + 4), 1, "expected initialized section");
assert.equal((u32(section + 8) & 7), 6, "section must be read/execute");
assert.equal(u32(section + 12), base);
assert.equal(u32(section + 16), payload);
assert.equal(u32(section + 20), binary.length);
for (const entry of sections) {
    assert(![4, 6, 9, 11].includes(u32(entry + 4)), "unexpected relocations or dynamic linkage");
}

// A final static executable may also carry a symbol table for diagnostics.
for (const table of sections.filter((entry) => u32(entry + 4) === 2)) {
    const start = u32(table + 16);
    const size = u32(table + 20);
    assert.equal(u32(table + 36), 16);
    for (let symbol = start + 16; symbol < start + size; symbol += 16) {
        assert.notEqual(u16(symbol + 14), 0, "undefined symbol");
    }
}

console.log(`${process.argv[3]}: ${binary.length} B at 0x${base.toString(16)}`);
