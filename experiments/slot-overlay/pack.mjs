// Produce only a sparse test fixture. Never write a flashable image.
import { readFileSync, writeFileSync } from 'node:fs'
import { crc32 } from 'node:zlib'
import assert from 'node:assert/strict'

const base = readFileSync(process.env.OVERLAY_BASE)
assert.equal(base.length, 11 * 1024 * 1024)
assert.equal(base.toString('ascii', 504, 512), 'RKnanoFW')
assert.ok(base.readUInt32LE(0x1f4) + 512 <= 1024 * 1024)
const dir = process.env.OVERLAY_DIR
writeFileSync(dir + '/header', base.subarray(0, 512))
const records = ['a', 'b', 'tone'].map((name, i) => {
  const code = readFileSync(dir + '/overlay-' + name + '.bin')
  assert.ok(code.length >= 2 && code.length <= 4096 && code.length % 2 === 0)
  console.log(name, code.length, "bytes")
  const descriptor = Buffer.alloc(24)
  const fields = [0x3152564f, 1, i + 1, code.length, 1, crc32(code)]
  fields.forEach((v, n) => descriptor.writeUInt32LE(v, 4 * n))
  const start = 1024 * 1024 + i * 9 * 512
  assert.ok(base.subarray(start, start + 9 * 512).every(v => v === 0))
  writeFileSync(dir + '/record-' + name, Buffer.concat([descriptor, code]))
  return Array.from(descriptor)
})
writeFileSync(dir + '/records.rs', 'const RECORDS:[[u8;24];3]=' + JSON.stringify(records) + ';\n')

// The probe receives expectations from the clean build, independently of
// the guest card. Sample both ends of each boot payload and the last LBA.
const sector = offset => {
  assert.equal(offset % 512, 0)
  return offset / 512
}
const resident = sector(0x400)
const companion = resident + sector(base.readUInt32LE(0x210))
const payloadEnd = companion + sector(base.readUInt32LE(0x230))
const mirror = sector(base.readUInt32LE(0x1f4))
assert.ok(payloadEnd < mirror && mirror < sector(base.length) - 1)
const sectors = [0, 1, resident, companion - 1, companion, payloadEnd - 1,
  payloadEnd, mirror, sector(base.length) - 1]
writeFileSync(dir + '/samples.rs', 'const SECTORS:[u32;' + sectors.length +
  ']=' + JSON.stringify(sectors) + ';\n')
writeFileSync(dir + '/samples.bin', Buffer.concat(sectors.map(lba =>
  base.subarray(lba * 512, (lba + 1) * 512))))

// Pin the two trusted binaries in the test kernel by length and checksum.
// Only the disposable guest card receives their executable bytes.
const signals = ['sustained', 'finite'].map((name, i) => {
  const bytes = readFileSync('target/signal-overlay/' + name + '.bin')
  assert.ok(bytes.length > 32 && bytes.length <= 16384 && bytes.length % 2 === 0)
  const start = 1024 * 1024 + i * 16384
  assert.ok(base.subarray(start, start + 16384).every(v => v === 0))
  writeFileSync(dir + '/' + name, bytes)
  return [bytes.length, crc32(bytes)]
})
writeFileSync(dir + '/signals.rs', 'const EXPECTED:[[u32;2];2]=' + JSON.stringify(signals) + ';\n')
