#!/usr/bin/env node
import { execFile } from 'node:child_process';
import { createHash, randomBytes, randomFillSync } from 'node:crypto';
import { constants } from 'node:fs';
import * as fs from 'node:fs/promises';
import { arch, platform, release } from 'node:os';
import { dirname, isAbsolute, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const root = fileURLToPath(new URL('../', import.meta.url));
const MiB = 1024 * 1024;
const roles = ['sd', 'internal'];
const fileProduct = 'Echo Nano File';
const scsiProducts = { sd: 'Nano SD Reader', internal: 'Internal Storage' };
const usage = `Usage:
  node scripts/qualify-usb-file.mjs --device nano --suite usb-file
    --firmware LABEL --sd-label LABEL --internal-label LABEL
    --sd-read FILE --internal-read FILE
    [--seconds 120] [--read-mib 16] [--sd-write-mib MIB]
    [--sd-sha256 HASH] [--internal-sha256 HASH] [--out DIR] [--label LABEL]

Read fixtures are paths relative to the selected volume roots.
Hashes apply to the measured prefix. Only --sd-write-mib enables a write trial.
Start in Control mode and wait for the prompt before selecting USB File.`;

function problem(outcome, message) {
  return Object.assign(new Error(message), { outcome });
}

export function parseArgs(args) {
  const values = new Map();
  const required = ['device', 'suite', 'firmware', 'sd-label', 'internal-label', 'sd-read', 'internal-read'];
  const optional = ['seconds', 'read-mib', 'sd-write-mib', 'sd-sha256', 'internal-sha256', 'out', 'label'];
  for (let index = 0; index < args.length; index += 2) {
    const arg = args[index];
    const key = arg.slice(2);
    const value = args[index + 1];
    if (!arg.startsWith('--') || ![...required, ...optional].includes(key) ||
        values.has(key) || !value?.trim() || value.startsWith('--')) {
      throw new Error(`invalid or duplicate option ${arg}, or missing value`);
    }
    values.set(key, value);
  }
  for (const key of required) {
    if (!values.has(key)) throw new Error(`missing --${key}`);
  }
  if (values.get('device') !== 'nano' || values.get('suite') !== 'usb-file') {
    throw new Error('expected --device nano --suite usb-file');
  }
  const integer = (key, fallback, max) => {
    const value = values.get(key);
    if (value === undefined) return fallback;
    if (!/^[0-9]+$/.test(value) || Number(value) < 1 || Number(value) > max) {
      throw new Error(`--${key} must be an integer from 1 to ${max}`);
    }
    return Number(value);
  };
  const targets = Object.fromEntries(roles.map((role) => {
    const label = values.get(`${role}-label`);
    const file = values.get(`${role}-read`);
    const expectedSha256 = values.get(`${role}-sha256`)?.toLowerCase() ?? null;
    if (file.split(/[\\/]/).some((part) => !part || part === '.' || part === '..') || /[:\x00]/.test(file)) {
      throw new Error(`--${role}-read must be a relative file path without traversal`);
    }
    if (expectedSha256 && !/^[a-f0-9]{64}$/.test(expectedSha256)) {
      throw new Error(`--${role}-sha256 must be a 64-digit hexadecimal hash`);
    }
    return [role, { label, file, expectedSha256 }];
  }));
  return {
    targets, firmware: values.get('firmware'), label: values.get('label') ?? null,
    out: values.get('out'), seconds: integer('seconds', 120, 900),
    readMiB: integer('read-mib', 16, 1024), writeMiB: integer('sd-write-mib', 0, 1024),
  };
}

function command(file, args, input) {
  return new Promise((done, reject) => {
    const child = execFile(file, args, { timeout: 8000, maxBuffer: 16 * MiB, windowsHide: true },
      (error, stdout) => error ? reject(error) : done(stdout));
    child.stdin.on('error', reject);
    child.stdin.end(input);
  });
}

export async function linuxVolumes(tree, usbParent) {
  const volumes = [];
  function collect(node, disk, hardware) {
    for (const mount of node.mountpoints ?? []) {
      if (mount) volumes.push({
        ...hardware, disk, id: node['maj:min'], uuid: node.uuid ?? null, label: node.label ?? '', mount,
      });
    }
    // Only direct filesystem partitions are candidates. Skip mapped devices.
    for (const child of node.children ?? []) {
      if (child.type === 'part') collect(child, disk, hardware);
    }
  }
  for (const disk of tree.blockdevices ?? []) {
    if (disk.type !== 'disk') continue;
    const hardware = await usbParent(disk.name);
    if (hardware) collect(disk, disk.name, hardware);
  }
  return volumes;
}

async function linuxUsbParent(name) {
  if (!/^[\w.-]+$/.test(name)) return null;
  let current;
  try {
    current = await fs.realpath(`/sys/class/block/${name}/device`);
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    throw error;
  }
  const lun = /:\d+:(0|1)$/.exec(current)?.[1];
  if (lun === undefined) return null;
  const scsiProduct = await optionalText(join(current, 'model'));
  for (let directory = current; directory.startsWith('/sys/devices/'); directory = dirname(directory)) {
    try {
      const vendor = (await fs.readFile(join(directory, 'idVendor'), 'utf8')).trim();
      const product = (await fs.readFile(join(directory, 'idProduct'), 'utf8')).trim();
      if (vendor !== '1209' || product !== '0001') return null;
      return { parent: directory, role: lun === '0' ? 'sd' : 'internal',
        usbProduct: await optionalText(join(directory, 'product')), scsiProduct };
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
  }
  return null;
}

async function optionalText(path) {
  try {
    return (await fs.readFile(path, 'utf8')).trim();
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
    return null;
  }
}

// ioreg provides USB ancestry and SCSI identity. diskutil supplies the mounted filesystem.
export function macMedia(registry) {
  const stack = [];
  const media = [];
  for (const line of registry.split('\n')) {
    const node = /^(.*?)\+-o (.*?)\s+<class\s/.exec(line);
    if (node) {
      while (stack.length && stack.at(-1).level >= node[1].length) stack.pop();
      stack.push({ level: node[1].length, name: node[2], lines: [] });
    } else if (stack.length) {
      const entry = stack.at(-1);
      entry.lines.push(line);
      const bsd = /"BSD Name" = "(disk\d+(?:s\d+)*)"/.exec(line)?.[1];
      if (!bsd) continue;
      const usb = stack.findLast(({ lines }) => lines.some((property) => /"idVendor" = \d+/.test(property)));
      if (!usb || !usb.lines.some((property) => /"idVendor" = 4617\s*$/.test(property)) ||
          !usb.lines.some((property) => /"idProduct" = 1\s*$/.test(property))) continue;
      const path = stack.slice(stack.indexOf(usb) + 1);
      const properties = path.flatMap(({ lines }) => lines);
      const names = path.map(({ name }) =>
        /^EchoLab (Nano SD Reader|Internal Storage) Media$/i.exec(name)?.[1]).filter(Boolean);
      for (const property of properties) {
        const product = /"Product Identification"\s*=\s*"([^"]+)"/i.exec(property)?.[1];
        if (product) names.push(product);
      }
      const sd = names.some((name) => name.trim() === scsiProducts.sd);
      const internal = names.some((name) => name.trim() === scsiProducts.internal);
      if (sd && internal) continue;
      const luns = new Set(properties.flatMap((property) =>
        [...property.matchAll(/"(?:SCSI )?Logical Unit Number"\s*=\s*(\d+)\b/g)].map((match) => match[1])));
      if (luns.size > 1) continue;
      const [lun] = luns;
      const role = sd && !internal ? 'sd' : internal && !sd ? 'internal'
        : lun === '0' ? 'sd' : lun === '1' ? 'internal' : null;
      if (role && (lun === undefined || lun === (role === 'sd' ? '0' : '1'))) {
        const parent = stack.slice(0, stack.indexOf(usb) + 1).map(({ name }) => name).join('/');
        const usbProduct = usb.lines.map((property) => /"USB Product Name" = "([^"]+)"/.exec(property)?.[1])
          .find(Boolean) ?? null;
        media.push({ parent, role, id: bsd, usbProduct, scsiProduct: sd || internal ? scsiProducts[role] : null });
      }
    }
  }
  return media;
}

const windowsDiscovery = String.raw`
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$rows = foreach ($disk in Get-CimInstance Win32_DiskDrive) {
  $instance = $disk.PNPDeviceID
  if ($instance -notmatch '^USBSTOR\\.*&([01])$') { continue }
  $lun = $Matches[1]
  $parent = $instance
  for ($depth = 0; $depth -lt 8 -and $parent -notmatch '^USB\\VID_'; $depth++) {
    $parent = (Get-PnpDeviceProperty -InstanceId $parent -KeyName 'DEVPKEY_Device_Parent').Data
    if (-not $parent) { break }
  }
  if ($parent -notmatch '^USB\\VID_1209&PID_0001(?:[&\\])') { continue }
  $description = (Get-PnpDeviceProperty -InstanceId $parent -KeyName 'DEVPKEY_Device_BusReportedDeviceDesc' -ErrorAction SilentlyContinue).Data
  foreach ($partition in Get-CimAssociatedInstance -InputObject $disk -ResultClassName Win32_DiskPartition) {
    foreach ($volume in Get-CimAssociatedInstance -InputObject $partition -ResultClassName Win32_LogicalDisk) {
      [pscustomobject]@{ parent = $parent; lun = $lun; disk = $instance; usbProduct = $description;
        id = ($partition.DeviceID + '/' + $volume.DeviceID); uuid = $volume.VolumeSerialNumber;
        label = $volume.VolumeName; mount = ($volume.DeviceID + '\') }
    }
  }
}
ConvertTo-Json -InputObject @($rows | Where-Object { $_ }) -Compress
`;

export function windowsVolumes(rows) {
  return rows.filter(({ parent, lun, mount }) =>
    /^USB\\VID_1209&PID_0001[&\\]/i.test(parent) && /^[01]$/.test(lun) && /^[A-Z]:\\$/i.test(mount))
    .map(({ lun, ...volume }) => {
      const model = /&Prod_([^&]+)&/i.exec(volume.disk ?? '')?.[1];
      const scsiProduct = Object.values(scsiProducts)
        .find((product) => product.toUpperCase() === model?.replaceAll('_', ' ').trim().toUpperCase()) ?? null;
      return { ...volume, scsiProduct, role: lun === '0' ? 'sd' : 'internal' };
    });
}

export async function discover(host = platform(), run = command, usbParent = linuxUsbParent) {
  if (host === 'linux') {
    const list = await run('lsblk', ['--json', '--output', 'NAME,TYPE,LABEL,UUID,MOUNTPOINTS,MAJ:MIN']);
    return linuxVolumes(JSON.parse(list), usbParent);
  }
  if (host === 'darwin') {
    const registry = await run('/usr/sbin/ioreg', ['-p', 'IOService', '-r', '-c', 'IOUSBHostDevice', '-l', '-w', '0']);
    const volumes = await Promise.all(macMedia(registry).map(async (media) => {
      const plist = await run('/usr/sbin/diskutil', ['info', '-plist', media.id]);
      const info = JSON.parse(await run('/usr/bin/plutil', ['-convert', 'json', '-o', '-', '-'], plist));
      if (!info.MountPoint || info.DeviceIdentifier !== media.id) return null;
      return { ...media, disk: info.ParentWholeDisk ?? media.id, mount: info.MountPoint,
        label: info.VolumeName ?? '', uuid: info.VolumeUUID ?? info.DiskUUID ?? null };
    }));
    return volumes.filter(Boolean);
  }
  if (host === 'win32') {
    const script = Buffer.from(windowsDiscovery, 'utf16le').toString('base64');
    return windowsVolumes(JSON.parse(await run('powershell.exe',
      ['-NoProfile', '-NonInteractive', '-EncodedCommand', script])));
  }
  throw problem('blocked', `unsupported host ${host}`);
}

function identity(volume) {
  return JSON.stringify([volume.parent, volume.role, volume.disk, volume.id,
    volume.uuid, volume.label, volume.mount, volume.usbProduct, volume.scsiProduct]);
}

export function requireWriteIdentity(selected) {
  if (roles.every((role) => selected[role].usbProduct === fileProduct) ||
      roles.every((role) => selected[role].scsiProduct === scsiProducts[role])) return;
  throw problem('blocked', 'SD write requires Echo Nano File USB product or both exact Nano SCSI names');
}

function select(volumes, targets) {
  const parents = new Set(volumes.map(({ parent }) => parent));
  if (parents.size > 1) throw problem('blocked', 'multiple Nano USB storage parents are mounted');
  const selected = {};
  for (const role of roles) {
    const matches = volumes.filter((volume) => volume.role === role && volume.label === targets[role].label);
    if (matches.length > 1) throw problem('blocked', `multiple mounts match the ${role} selector`);
    if (matches.length === 1) selected[role] = matches[0];
  }
  if (selected.sd && selected.internal &&
      (selected.sd.mount === selected.internal.mount || selected.sd.disk === selected.internal.disk)) {
    throw problem('blocked', 'SD and internal storage must be distinct disks and mounts');
  }
  return selected;
}

function checkSignal(signal) {
  if (signal?.aborted) throw problem('interrupted', String(signal.reason));
}

export async function waitForMounts(options, report, scan, {
  now = () => performance.now(), pause = delay, ready = console.log, signal,
} = {}) {
  if ((await scan()).length) {
    throw problem('blocked', 'Nano storage is already mounted at baseline. Start from Control mode.');
  }
  checkSignal(signal);
  const started = now();
  ready('Baseline complete. Select USB File on the Nano now. Leave both volumes attached.');
  const deadline = started + options.seconds * 1000;
  let selected;
  do {
    checkSignal(signal);
    const volumes = await scan();
    const observedAt = now();
    report.lastMounts = volumes;
    if (observedAt > deadline) break;
    selected = select(volumes, options.targets);
    for (const role of roles) {
      const first = report.mounts[role];
      if (first && (!selected[role] || identity(first.volume) !== identity(selected[role]))) {
        throw problem('failed', `${role} mount disappeared or changed during discovery`);
      }
      if (!first && selected[role]) {
        report.mounts[role] = { firstSeenMs: Math.round(observedAt - started), volume: selected[role] };
      }
    }
    if (selected.sd && selected.internal) return selected;
    if (observedAt >= deadline) break;
    await pause(Math.min(500, deadline - observedAt));
  } while (now() <= deadline);
  const missing = roles.filter((role) => !report.mounts[role]);
  throw problem('timed-out', `selected mounts missing at deadline: ${missing.join(', ')}`);
}

function sameFile(before, after) {
  return before.dev === after.dev && before.ino === after.ino;
}

async function mountStamp(volume) {
  if (!isAbsolute(volume.mount)) throw problem('blocked', 'host returned a nonabsolute mount path');
  const path = await fs.realpath(volume.mount);
  const stamp = await fs.lstat(path, { bigint: true });
  if (relative(path, volume.mount) || !stamp.isDirectory()) {
    throw problem('blocked', `unsafe mount path for ${volume.role}`);
  }
  return { path, stamp };
}

async function validateMounts(selected, stamps, targets, scan) {
  const current = select(await scan(), targets);
  for (const role of roles) {
    if (!current[role] || identity(current[role]) !== identity(selected[role]) ||
        !sameFile(stamps[role].stamp, (await mountStamp(current[role])).stamp)) {
      throw problem('failed', `${role} mount identity changed`);
    }
  }
}

async function openFixture(mount, fixture) {
  const pieces = fixture.split(/[\\/]/);
  let path = mount.path;
  for (const [index, piece] of pieces.entries()) {
    path = join(path, piece);
    const stat = await fs.lstat(path, { bigint: true });
    const last = index === pieces.length - 1;
    if (stat.dev !== mount.stamp.dev || (last ? !stat.isFile() : !stat.isDirectory()) ||
        relative(path, await fs.realpath(path))) {
      throw problem('blocked', 'fixture must be a regular file within the selected mount, without links');
    }
    if (last) {
      const file = await fs.open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) |
        (constants.O_NONBLOCK ?? 0));
      try {
        const opened = await file.stat({ bigint: true });
        if (!opened.isFile() || !sameFile(stat, opened)) {
          throw problem('blocked', 'fixture identity changed while opening');
        }
        return file;
      } catch (error) {
        await file.close();
        throw error;
      }
    }
  }
}

function measurement(bytes, ms) {
  return { bytes, ms, mibPerSecond: ms > 0 ? bytes / MiB / (ms / 1000) : null };
}

export async function measureRead(file, limit, signal) {
  const before = await file.stat({ bigint: true });
  const length = before.size < BigInt(limit) ? Number(before.size) : limit;
  if (length <= 0) throw problem('failed', 'read fixture is empty');
  const buffer = Buffer.allocUnsafe(Math.min(MiB, length));
  const hash = createHash('sha256');
  let offset = 0;
  const start = performance.now();
  while (offset < length) {
    checkSignal(signal);
    const { bytesRead } = await file.read(buffer, 0, Math.min(buffer.length, length - offset), offset);
    if (!bytesRead) throw problem('failed', 'unexpected EOF during benchmark read');
    hash.update(buffer.subarray(0, bytesRead));
    offset += bytesRead;
  }
  const ms = performance.now() - start;
  const after = await file.stat({ bigint: true });
  if (before.size !== after.size || before.mtimeNs !== after.mtimeNs) {
    throw problem('failed', 'file changed during benchmark read');
  }
  return { ...measurement(offset, ms), sha256: hash.digest('hex'), wholeFile: before.size === BigInt(offset),
    evidence: offset < limit ? 'short-fixture' : 'requested-length' };
}

async function checkOwned(file, path, mount, expectedSize, io) {
  const owned = await file.stat({ bigint: true });
  if (!owned.isFile() || owned.ino === 0n || owned.dev !== mount.stamp.dev ||
      (expectedSize !== undefined && owned.size !== expectedSize)) {
    throw problem('failed', 'temporary SD file handle has the wrong identity or length');
  }
  const named = await io.lstat(path, { bigint: true });
  if (!named.isFile() || !sameFile(owned, named) || named.size !== owned.size ||
      relative(path, await io.realpath(path))) {
    throw problem('failed', 'test file pathname no longer identifies the file created by this run');
  }
  return owned;
}

export async function writeTrial(mount, bytes, result, revalidate, signal, io = fs) {
  const space = await io.statfs(mount.path, { bigint: true });
  if (space.bavail * space.bsize < BigInt(bytes + 16 * MiB)) {
    throw problem('blocked', 'SD has insufficient space for the requested trial and 16 MiB reserve');
  }
  await revalidate();
  checkSignal(signal);
  const path = join(mount.path, `opendac-usb-file-${randomBytes(16).toString('hex')}.tmp`);
  const file = await io.open(path, 'wx', 0o600);
  result.file = path;
  result.cleanup = 'pending';
  let expectedSize = 0n;
  let failure;
  let reader;
  try {
    await checkOwned(file, path, mount, expectedSize, io);
    expectedSize = undefined; // A failed write can leave a partial file for cleanup.
    const buffer = Buffer.allocUnsafe(Math.min(MiB, bytes));
    const hash = createHash('sha256');
    let offset = 0;
    const start = performance.now();
    while (offset < bytes) {
      checkSignal(signal);
      const length = Math.min(buffer.length, bytes - offset);
      randomFillSync(buffer, 0, length);
      hash.update(buffer.subarray(0, length));
      let written = 0;
      while (written < length) {
        const { bytesWritten } = await file.write(buffer, written, length - written, offset + written);
        if (!bytesWritten) throw problem('failed', 'zero-byte write to the temporary SD file');
        written += bytesWritten;
      }
      offset += length;
    }
    expectedSize = BigInt(bytes);
    const writeMs = performance.now() - start;
    const syncStart = performance.now();
    await file.sync();
    const fsyncMs = performance.now() - syncStart;
    result.write = { ...measurement(bytes, performance.now() - start), writeMs, fsyncMs };
    result.expectedSha256 = hash.digest('hex');
    await revalidate();
    // FAT can assign a new inode when the first clusters are allocated.
    const owned = await checkOwned(file, path, mount, expectedSize, io);
    reader = await io.open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) |
      (constants.O_NONBLOCK ?? 0));
    const opened = await reader.stat({ bigint: true });
    if (!opened.isFile() || !sameFile(owned, opened) || opened.size !== expectedSize) {
      throw problem('failed', 'SD readback file has the wrong identity or length');
    }
    result.readback = await measureRead(reader, bytes, signal);
    result.integrity = result.readback.sha256 === result.expectedSha256 ? 'matched' : 'mismatch';
    if (result.integrity !== 'matched') throw problem('failed', 'SD readback SHA-256 mismatch');
  } catch (error) {
    failure = error;
  } finally {
    try {
      await reader?.close();
      await revalidate();
      await checkOwned(file, path, mount, expectedSize, io);
      await io.unlink(path);
      result.cleanup = 'removed';
    } catch (error) {
      result.cleanup = 'unverified';
      result.cleanupError = error.message;
      failure ??= problem('failed', 'could not safely verify removal of the temporary SD file');
    } finally {
      try {
        await file.close();
      } catch (error) {
        failure ??= error;
      }
    }
  }
  if (failure) throw failure;
}

const limitations = [
  'Mount times are sampled from the host prompt and include operator reaction, host automount and discovery time.',
  'Reads and immediate readback use buffered host I/O. Cache effects are included and persistence across eject is untested.',
  'Write timing includes buffer generation, hashing, filesystem activity and fsync. Read timing includes hashing.',
  'Nano USB identity and USB storage LUNs are host-reported. Firmware label is operator-supplied.',
  'No negotiated USB speed, bus traffic, firmware counters or automatic eject checks are captured.',
  'The script opens internal storage read-only. OS indexing, metadata and automount may issue their own writes.',
];

async function restrictWindowsReports(directory) {
  const encoded = Buffer.from(directory, 'utf8').toString('base64');
  const script = `
$ErrorActionPreference = 'Stop'
$directory = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('${encoded}'))
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
$acl = Get-Acl -LiteralPath $directory
$acl.SetAccessRuleProtection($true, $false)
foreach ($rule in $acl.Access) { $acl.RemoveAccessRuleSpecific($rule) }
$rule = [Security.AccessControl.FileSystemAccessRule]::new(
  $sid, 'FullControl', 'ContainerInherit, ObjectInherit', 'None', 'Allow')
$acl.AddAccessRule($rule)
Set-Acl -LiteralPath $directory -AclObject $acl
`;
  await command('powershell.exe', ['-NoProfile', '-NonInteractive', '-EncodedCommand',
    Buffer.from(script, 'utf16le').toString('base64')]);
}

async function outputFiles(out) {
  const repo = await fs.realpath(root);
  const directory = out ? resolve(out) : join(repo, 'target', 'qualification');
  const repoStat = await fs.stat(repo);
  if (!out) {
    // Create only the standard directories and verify each before using it.
    for (const part of [join(repo, 'target'), directory]) {
      try {
        await fs.mkdir(part, { mode: 0o700 });
      } catch (error) {
        if (error.code !== 'EEXIST') throw error;
      }
      if (relative(part, await fs.realpath(part)) || (await fs.stat(part)).dev !== repoStat.dev) {
        throw new Error('default report directory must be on the repository filesystem');
      }
    }
  }
  const parent = out ? dirname(directory) : directory;
  if (relative(parent, await fs.realpath(parent)) || (await fs.stat(parent)).dev !== repoStat.dev) {
    throw new Error('report parent must already exist on the repository filesystem, without redirects');
  }
  const created = out ? directory : await fs.mkdtemp(join(directory, 'usb-file-'));
  if (out) await fs.mkdir(created, { mode: 0o700 });
  if (platform() === 'win32') await restrictWindowsReports(created);
  const json = await fs.open(join(created, 'report.json'), 'wx', 0o600);
  try {
    const markdown = await fs.open(join(created, 'report.md'), 'wx', 0o600);
    return { created, json, markdown };
  } catch (error) {
    await json.close();
    throw error;
  }
}

function markdown(report) {
  const lines = [
    '# Nano USB File qualification', '',
    `Outcome **${report.outcome}**`, '',
    '| Volume | First observed (ms) | Read bytes | Read MiB/s | Read integrity | Read evidence |',
    '| --- | ---: | ---: | ---: | --- | --- |',
  ];
  for (const role of roles) {
    const read = report.reads[role];
    lines.push(`| ${role} | ${report.mounts[role]?.firstSeenMs ?? '—'} | ${read?.bytes ?? '—'} | ${read?.mibPerSecond?.toFixed(2) ?? '—'} | ${read?.integrity ?? '—'} | ${read?.evidence === 'short-fixture' ? 'Short fixture' : read?.evidence ?? '—'} |`);
  }
  const write = report.sdWrite;
  lines.push('', `SD write **${write.status}**. Cleanup **${write.cleanup ?? 'not needed'}**.`, '');
  if (write.write) {
    lines.push(`Wrote ${write.write.bytes} bytes at ${write.write.mibPerSecond?.toFixed(2) ?? '—'} MiB/s including fsync (${write.write.fsyncMs.toFixed(1)} ms).`, '');
  }
  if (write.readback) {
    lines.push(`Read back ${write.readback.bytes} bytes at ${write.readback.mibPerSecond?.toFixed(2) ?? '—'} MiB/s. SHA-256 ${write.integrity}.`, '');
  }
  // Indent machine data so operator-provided values cannot inject Markdown.
  const detail = { started: report.started, firmware: report.firmware, host: report.host,
    label: report.label, error: report.error, cleanupError: write.cleanupError, temporaryFile: write.file };
  lines.push(...JSON.stringify(detail, null, 2).split('\n').map((line) => `    ${line}`), '',
    '## Limitations', '', ...report.limitations.map((line) => `- ${line}`), '');
  return lines.join('\n');
}

export async function qualify(options, { scan = discover, signal, ...clock } = {}) {
  const output = await outputFiles(options.out);
  const report = {
    schemaVersion: 1, device: 'nano', suite: 'usb-file', started: new Date().toISOString(),
    firmware: options.firmware, label: options.label, host: { os: platform(), release: release(), arch: arch() },
    request: { targets: options.targets, timeoutSeconds: options.seconds, readMiB: options.readMiB,
      sdWriteMiB: options.writeMiB },
    outcome: 'passed', mounts: {}, reads: {}, limitations,
    sdWrite: { status: options.writeMiB ? 'pending' : 'disabled' },
  };
  try {
    const selected = await waitForMounts(options, report, scan, { ...clock, signal });
    if (options.writeMiB) requireWriteIdentity(selected);
    const stamps = Object.fromEntries(await Promise.all(roles.map(async (role) =>
      [role, await mountStamp(selected[role])])));
    if (stamps.sd.stamp.dev === stamps.internal.stamp.dev) {
      throw problem('blocked', 'selected mounts must be on distinct filesystems');
    }
    const reportDevice = (await output.json.stat({ bigint: true })).dev;
    if (roles.some((role) => stamps[role].stamp.dev === reportDevice)) {
      throw problem('blocked', 'the report filesystem overlaps a selected mount');
    }
    const revalidate = () => validateMounts(selected, stamps, options.targets, scan);
    for (const role of roles) {
      checkSignal(signal);
      await revalidate();
      const target = options.targets[role];
      const file = await openFixture(stamps[role], target.file);
      try {
        const sample = await measureRead(file, options.readMiB * MiB, signal);
        sample.integrity = target.expectedSha256 === null ? 'hash recorded'
          : sample.sha256 === target.expectedSha256 ? 'matched' : 'mismatch';
        report.reads[role] = sample;
      } finally {
        await file.close();
      }
    }
    if (roles.some((role) => report.reads[role].integrity === 'mismatch')) {
      throw problem('failed', 'read fixture SHA-256 mismatch');
    }
    if (options.writeMiB) {
      report.sdWrite.status = 'running';
      await writeTrial(stamps.sd, options.writeMiB * MiB, report.sdWrite, revalidate, signal);
      report.sdWrite.status = 'passed';
    }
    await revalidate();
    checkSignal(signal);
    if (roles.some((role) => report.reads[role].evidence === 'short-fixture')) {
      report.outcome = 'limited';
    }
  } catch (error) {
    report.outcome = error.outcome ?? 'failed';
    report.error = error.message;
    if (report.sdWrite.status === 'pending') report.sdWrite.status = 'skipped';
    if (report.sdWrite.status === 'running') report.sdWrite.status = 'failed';
  } finally {
    report.finished = new Date().toISOString();
    try {
      await Promise.allSettled([
        output.json.writeFile(JSON.stringify(report, null, 2) + '\n'),
        output.markdown.writeFile(markdown(report)),
      ]).then((results) => {
        const failure = results.find(({ status }) => status === 'rejected');
        if (failure) throw failure.reason;
      });
    } finally {
      await Promise.all([output.json.close(), output.markdown.close()]);
    }
  }
  return { report, directory: output.created };
}

async function main(args) {
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) {
    console.log(usage);
    return;
  }
  const options = parseArgs(args);
  const controller = new AbortController();
  const interrupt = (signal) => controller.abort(signal);
  process.on('SIGINT', interrupt);
  process.on('SIGTERM', interrupt);
  try {
    const { report, directory } = await qualify(options, { signal: controller.signal });
    console.log(`USB File qualification ${report.outcome}. Private reports: ${directory}`);
    process.exitCode = report.outcome === 'passed' ? 0 : 1;
  } finally {
    process.off('SIGINT', interrupt);
    process.off('SIGTERM', interrupt);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 2;
  });
}
