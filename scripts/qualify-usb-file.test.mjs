import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import {
  discover, measureRead, parseArgs, qualify, requireWriteIdentity, waitForMounts, writeTrial,
} from './qualify-usb-file.mjs';

const args = [
  '--device', 'nano', '--suite', 'usb-file', '--firmware', 'bench-build',
  '--sd-label', 'BENCH SD', '--internal-label', 'ECHO NANO',
  '--sd-read', 'music/sd.bin', '--internal-read', 'existing.bin',
];
const options = parseArgs(args);
const sd = { parent: 'usb1', role: 'sd', disk: 'disk2', id: 'disk2s1', uuid: 'sd',
  mount: '/Volumes/BENCH SD', label: 'BENCH SD' };
const internal = { parent: 'usb1', role: 'internal', disk: 'disk3', id: 'disk3s1', uuid: 'internal',
  mount: '/Volumes/ECHO NANO', label: 'ECHO NANO' };

async function temporary(t) {
  const dir = await fs.mkdtemp(join(process.cwd(), '.usb-file-test-'));
  t.after(() => fs.rm(dir, { recursive: true }));
  return dir;
}

function mockedClock() {
  let time = 0;
  return { now: () => time, ready: () => {}, pause: async (ms) => { time += ms; } };
}

test('parse requires explicit targets, limits sizes and defaults to read-only', () => {
  assert.equal(options.writeMiB, 0);
  assert.equal(options.seconds, 120);
  assert.equal(parseArgs([...args, '--sd-write-mib', '8']).writeMiB, 8);
  assert.throws(() => parseArgs(args.slice(0, -2)), /missing --internal-read/);
  assert.throws(() => parseArgs([...args, '--sd-write-mib', '0']), /integer/);
  assert.throws(() => parseArgs([...args, '--sd-sha256', 'bad']), /hexadecimal/);
  for (const unsafe of ['../other.bin', '/abs.bin', 'dir/../../file', 'C:\\other', '\\\\server\\share']) {
    assert.throws(() => parseArgs([...args.slice(0, -1), unsafe]), /relative file path/);
  }
});

test('Linux discovery joins partitions to USB LUN ancestry and ignores mapped devices', async () => {
  const volume = (name, type, mount, label, number) =>
    ({ name, type, mountpoints: [mount], label, uuid: name, 'maj:min': number });
  const disk = (name, children) => ({ ...volume(name, 'disk', null), children });
  const tree = { blockdevices: [
    disk('sdb', [volume('sdb1', 'part', '/media/sd', 'BENCH SD', '8:17'),
      volume('dm-0', 'crypt', '/media/ignore', 'IGNORE', '252:0')]),
    disk('sdc', [volume('sdc1', 'part', '/media/internal', 'ECHO NANO', '8:33')]),
    disk('sdd', [volume('sdd1', 'part', '/media/decoy', 'BENCH SD', '8:49')]),
  ] };
  const mounts = await discover('linux', async (command) => {
    assert.equal(command, 'lsblk');
    return JSON.stringify(tree);
  }, async (diskName) => ({
    sdb: { parent: 'usb1', role: 'sd', usbProduct: 'Echo Nano File', scsiProduct: 'Nano SD Reader' },
    sdc: { parent: 'usb1', role: 'internal', usbProduct: 'Echo Nano File', scsiProduct: 'Internal Storage' },
  })[diskName]);
  assert.deepEqual(mounts.map(({ role, id }) => [role, id]), [['sd', '8:17'], ['internal', '8:33']]);
  assert.doesNotThrow(() => requireWriteIdentity({ sd: mounts[0], internal: mounts[1] }));
});

test('macOS discovery joins IORegistry USB ancestry with diskutil mount information', async (t) => {
  const macSd = { ...sd, disk: 'disk4', id: 'disk4s1' };
  const macInternal = { ...internal, disk: 'disk5', id: 'disk5' };
  const registry = `+-o Echo Nano File@01100000  <class IOUSBHostDevice, id 0x1>
  | "idVendor" = 4617
  | "idProduct" = 1
  | "USB Product Name" = "Echo Nano File"
  +-o IOSCSIPeripheralDeviceNub@0  <class IOSCSIPeripheralDeviceNub, id 0x2>
  | | "Protocol Characteristics" = {"SCSI Logical Unit Number"=0}
  | +-o EchoLab Nano SD Reader Media  <class IOMedia, id 0x3>
  |   | "BSD Name" = "disk4"
  |   +-o Untitled 1  <class IOMedia, id 0x4>
  |       "BSD Name" = "disk4s1"
  +-o IOSCSIPeripheralDeviceNub@1  <class IOSCSIPeripheralDeviceNub, id 0x5>
    | "Protocol Characteristics" = {"SCSI Logical Unit Number"=1}
    +-o EchoLab Internal Storage Media  <class IOMedia, id 0x6>
        "BSD Name" = "disk5"
+-o Other Reader@02100000  <class IOUSBHostDevice, id 0x8>
  | "idVendor" = 4618
  | "idProduct" = 1
  +-o EchoLab Nano SD Reader Media  <class IOMedia, id 0x9>
      "BSD Name" = "disk6"
`;
  const runner = (sdIdentifier) => async (command, arguments_, input) => {
    if (command.endsWith('/ioreg')) return registry;
    if (command.endsWith('/plutil')) return input;
    assert.ok(command.endsWith('/diskutil'));
    const id = arguments_.at(-1);
    assert.notEqual(id, 'disk6');
    const volume = { [macSd.id]: macSd, [macInternal.id]: macInternal }[id];
    return JSON.stringify({ DeviceIdentifier: id === macSd.id ? sdIdentifier : id, MountPoint: volume?.mount,
      ParentWholeDisk: id === macSd.id ? macSd.disk : undefined, VolumeName: volume?.label,
      VolumeUUID: volume?.uuid });
  };
  await t.test('accepts both the SD partition and the internal whole-disk filesystem', async () => {
    const mounts = await discover('darwin', runner(macSd.id));
    assert.deepEqual(mounts.map(({ role, disk, id, mount }) => [role, disk, id, mount]),
      [macSd, macInternal].map(({ role, disk, id, mount }) => [role, disk, id, mount]));
    assert.doesNotThrow(() => requireWriteIdentity({ sd: mounts[0], internal: mounts[1] }));
  });

  await t.test('rejects a mounted volume with a mismatched DeviceIdentifier', async () => {
    const mounts = await discover('darwin', runner('disk6s1'));
    assert.deepEqual(mounts.map(({ id }) => id), [macInternal.id]);
  });
});

test('Windows discovery accepts matching USBSTOR LUNs and exact inquiry products', async () => {
  const parent = 'USB\\VID_1209&PID_0001\\port';
  const rows = [
    { parent, lun: '0', disk: 'USBSTOR\\Disk&Ven_EchoLab&Prod_Nano_SD_Reader__&Rev_1.00\\port&0', mount: 'E:\\' },
    { parent, lun: '1', disk: 'USBSTOR\\Disk&Ven_EchoLab&Prod_Internal_Storage&Rev_1.00\\port&1', mount: 'F:\\' },
    { parent: 'USB\\VID_1209&PID_0002\\other', lun: '0', mount: 'G:\\' },
  ];
  const mounts = await discover('win32', async (command, arguments_) => {
    assert.equal(command, 'powershell.exe');
    assert.equal(arguments_[2], '-EncodedCommand');
    return JSON.stringify(rows);
  });
  assert.deepEqual(mounts.map(({ role, mount }) => [role, mount]), [['sd', 'E:\\'], ['internal', 'F:\\']]);
  assert.doesNotThrow(() => requireWriteIdentity({ sd: mounts[0], internal: mounts[1] }));
});

test('shared VID/PID and matching labels cannot authorize a write', () => {
  const decoy = { sd: { ...sd, usbProduct: 'OpenDAC Live', scsiProduct: 'Nano SD Reader' },
    internal: { ...internal, usbProduct: 'OpenDAC Live', scsiProduct: 'Internal Storage 2' } };
  assert.throws(() => requireWriteIdentity(decoy), { outcome: 'blocked' });
  assert.throws(() => requireWriteIdentity({ sd: { ...sd, usbProduct: 'Echo Nano File' }, internal }),
    { outcome: 'blocked' });
  assert.doesNotThrow(() => requireWriteIdentity({
    sd: { ...sd, usbProduct: 'Echo Nano File' }, internal: { ...internal, usbProduct: 'Echo Nano File' },
  }));
});

test('mount timing begins before the switch and waits for delayed internal storage', async () => {
  const clock = mockedClock();
  let ready = false;
  const report = { mounts: {} };
  const scan = async () => {
    if (!ready || clock.now() < 1000) return [];
    return clock.now() < 39000 ? [sd] : [sd, internal];
  };
  assert.deepEqual(await waitForMounts(options, report, scan, { ...clock, ready: () => { ready = true; } }),
    { sd, internal });
  assert.equal(report.mounts.sd.firstSeenMs, 1000);
  assert.equal(report.mounts.internal.firstSeenMs, 39000);
});

test('mount discovery blocks stale or ambiguous mounts and reports timeouts and loss', async () => {
  async function expect(samples, outcome, message) {
    let next = 0;
    const report = { mounts: {} };
    await assert.rejects(waitForMounts({ ...options, seconds: 1 }, report,
      async () => samples[Math.min(next++, samples.length - 1)], mockedClock()), { outcome, message });
    return report;
  }
  await expect([[sd]], 'blocked', /already mounted/);
  await expect([[], [sd, { ...internal, parent: 'usb2' }]], 'blocked', /multiple Nano/);
  await expect([[], [sd, { ...sd, mount: '/other' }]], 'blocked', /multiple mounts/);
  await expect([[], [sd], []], 'failed', /disappeared/);
  const report = await expect([[], [sd]], 'timed-out', /internal/);
  assert.equal(report.mounts.sd.volume, sd);
});

test('fixture reads report exact prefix hash and flag short samples', async (t) => {
  const path = join(await temporary(t), 'fixture.bin');
  await fs.writeFile(path, 'abcdefghij');
  const handle = await fs.open(path, 'r');
  try {
    const prefix = await measureRead(handle, 4);
    assert.equal(prefix.sha256, createHash('sha256').update('abcd').digest('hex'));
    assert.equal(prefix.evidence, 'requested-length');
    assert.equal(prefix.wholeFile, false);
    const short = await measureRead(handle, 1024);
    assert.equal(short.bytes, 10);
    assert.equal(short.evidence, 'short-fixture');
    assert.equal(short.wholeFile, true);
  } finally {
    await handle.close();
  }
});

test('write trial syncs, checks readback, and removes only its own file', async (t) => {
  const path = await temporary(t);
  const mount = { path, stamp: await fs.stat(path, { bigint: true }) };
  await fs.writeFile(join(path, 'keep.bin'), 'keep');
  const result = {};
  await writeTrial(mount, 1024 * 1024, result, async () => {});
  assert.equal(result.integrity, 'matched');
  assert.equal(result.cleanup, 'removed');
  assert.equal(result.readback.sha256, result.expectedSha256);
  assert.ok(result.write.fsyncMs >= 0);
  assert.deepEqual(await fs.readdir(path), ['keep.bin']);
});

test('cleanup refuses a replacement file at the temporary pathname', async (t) => {
  const path = await temporary(t);
  const mount = { path, stamp: await fs.stat(path, { bigint: true }) };
  const result = {};
  let rechecks = 0;
  await assert.rejects(writeTrial(mount, 1024, result, async () => {
    if (++rechecks === 2) {
      await fs.rename(result.file, join(path, 'original.bin'));
      await fs.writeFile(result.file, 'replacement');
    }
  }), /no longer identifies/);
  assert.equal(result.cleanup, 'unverified');
  assert.equal(await fs.readFile(result.file, 'utf8'), 'replacement');
});

test('write trial uses the live exclusive handle across an injected FAT inode change', async (t) => {
  for (const replacementAt of [null, 'readback', 'cleanup']) {
    await t.test(replacementAt ? `rejects replacement before ${replacementAt}` : 'reads back and removes the original',
      async (t) => {
        const path = await temporary(t);
        const mount = { path, stamp: await fs.stat(path, { bigint: true }) };
        const result = {};
        let originalInode;
        let synced = false;
        let writerClosed = false;
        const writerStats = [];
        function withInjectedInode(stat) {
          if (stat.ino === originalInode) stat.ino = synced ? 2n : 1n;
          else stat.ino = 3n;
          return stat;
        }
        const io = {
          ...fs,
          async open(name, flags, mode) {
            const handle = await fs.open(name, flags, mode);
            if (flags === 'wx') originalInode = (await handle.stat({ bigint: true })).ino;
            return {
              async stat(options) {
                const stat = withInjectedInode(await handle.stat(options));
                if (flags === 'wx') writerStats.push([stat.ino, stat.size]);
                return stat;
              },
              async sync() {
                await handle.sync();
                synced = true;
              },
              write: handle.write.bind(handle),
              read: handle.read.bind(handle),
              async close() {
                await handle.close();
                if (flags === 'wx') writerClosed = true;
              },
            };
          },
          async lstat(name, options) {
            return withInjectedInode(await fs.lstat(name, options));
          },
          async unlink(name) {
            assert.equal(writerClosed, false);
            await fs.unlink(name);
          },
        };
        let rechecks = 0;
        const moved = join(path, 'original.bin');
        const bytes = 1024;
        const trial = writeTrial(mount, bytes, result, async () => {
          const phase = [null, 'readback', 'cleanup'][rechecks++];
          if (replacementAt && phase === replacementAt) {
            await fs.rename(result.file, moved);
            await fs.copyFile(moved, result.file);
          }
        }, undefined, io);
        if (replacementAt) {
          await assert.rejects(trial, replacementAt === 'readback'
            ? /pathname no longer identifies/ : /could not safely verify removal/);
          assert.equal(result.cleanup, 'unverified');
          assert.match(result.cleanupError, /pathname no longer identifies/);
          assert.deepEqual(await fs.readFile(result.file), await fs.readFile(moved));
          assert.equal(result.integrity, replacementAt === 'cleanup' ? 'matched' : undefined);
        } else {
          await trial;
          assert.equal(result.integrity, 'matched');
          assert.equal(result.cleanup, 'removed');
          assert.deepEqual(await fs.readdir(path), []);
        }
        assert.deepEqual(writerStats, [[1n, 0n], [2n, BigInt(bytes)], [2n, BigInt(bytes)]]);
        assert.equal(writerClosed, true);
      });
  }
});

test('a timed-out run creates both private reports with the captured provenance', async (t) => {
  const out = join(await temporary(t), 'report');
  const { report } = await qualify({ ...options, out, seconds: 1 }, {
    scan: async () => [], ...mockedClock(),
  });
  assert.equal(report.outcome, 'timed-out');
  assert.equal(report.firmware, 'bench-build');
  assert.equal(report.sdWrite.status, 'disabled');
  const json = join(out, 'report.json');
  assert.equal(JSON.parse(await fs.readFile(json, 'utf8')).outcome, 'timed-out');
  assert.match(await fs.readFile(join(out, 'report.md'), 'utf8'), /timed-out/);
  if (process.platform !== 'win32') {
    assert.equal((await fs.stat(out)).mode & 0o777, 0o700);
    assert.equal((await fs.stat(json)).mode & 0o777, 0o600);
  }
});

test('opt-in qualification blocks a shared VID/PID pair before opening fixtures', async (t) => {
  const out = join(await temporary(t), 'report');
  let baseline = true;
  const { report } = await qualify({ ...options, out, writeMiB: 8 }, {
    scan: async () => {
      if (baseline) {
        baseline = false;
        return [];
      }
      return [sd, internal];
    },
    ...mockedClock(),
  });
  assert.equal(report.outcome, 'blocked');
  assert.match(report.error, /requires Echo Nano File USB product/);
  assert.deepEqual(report.reads, {});
  assert.equal(report.sdWrite.status, 'skipped');
});
