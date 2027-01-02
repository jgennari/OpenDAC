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
