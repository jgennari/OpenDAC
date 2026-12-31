#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';

function findObjdump() {
  if (process.env.LLVM_OBJDUMP) return process.env.LLVM_OBJDUMP;
  const sysroot = execFileSync('rustc', ['--print', 'sysroot'], { encoding: 'utf8' }).trim();
  const version = execFileSync('rustc', ['-vV'], { encoding: 'utf8' });
  const host = /^host: (\S+)/m.exec(version)?.[1];
  if (!host) throw new Error('cannot identify Rust host for llvm-tools');
  const program = join(sysroot, 'lib', 'rustlib', host, 'bin', 'llvm-objdump');
  if (!existsSync(program)) {
    throw new Error('llvm-objdump required: run rustup component add llvm-tools or set LLVM_OBJDUMP');
  }
  return program;
}

const rustPanic = /(?:rust_begin_unwind|core::(?:panicking|.*::panic_[^:]*)|panic_cannot_unwind)/;
const unsupported = /(?:__cxa_(?:throw|rethrow|pure_virtual)|_Unwind_\w+|rust_panic_with_hook|^abort$)/;
const normalize = (name) => name.replace(/::h[0-9a-f]{16}\b/g, '');

function disassemble(program, file) {
  const output = execFileSync(program, ['-d', '--demangle', '--no-show-raw-insn', file], {
    encoding: 'utf8', maxBuffer: 16 * 1024 * 1024,
  });
  if (!/file format elf32-littlearm\b/.test(output)) {
    throw new Error('expected a linked ARM ELF');
  }
  const functions = new Map();
  let owner;
  for (const line of output.split('\n')) {
    const label = /^([0-9a-f]+) <(.+)>:$/.exec(line);
    if (label) {
      owner = { name: label[2], edges: [], instructions: [], indirect: 0 };
      functions.set(Number.parseInt(label[1], 16), owner);
      continue;
    }
    const instruction = /^\s*([0-9a-f]+):\s+([a-z].*)/.exec(line);
    if (owner && instruction) owner.instructions.push(instruction.slice(1));
    const branch = /^\s*([0-9a-f]+):\s+b(?:l|lx|x|eq|ne|cs|hs|cc|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le)?(?:\.[nw])?\s+0x([0-9a-f]+) <(.+?)>/.exec(line);
    if (owner && branch) {
      owner.edges.push({
        site: branch[1],
        target: Number.parseInt(branch[2], 16),
        name: branch[3].replace(/\+0x[0-9a-f]+$/, ''),
      });
    }
    if (owner && /^\s*[0-9a-f]+:\s+blx\s+(?:r\d+|ip|lr)\b/.test(line)) {
      owner.indirect++;
    }
  }
  return functions;
}

function audit(program, file, worker) {
  const functions = disassemble(program, file);
  const decoder = worker ? disassemble(program, worker) : functions;
  const byName = (name) => [...functions].find(([, fn]) => name.test(fn.name));
  const fault = byName(/^fault$/);
  const entry = byName(/^player_crash_entry$/);
  const calFault = [...decoder].find(([, fn]) => fn.name === 'opendac_decode_core_fault');
  const calPark = [...decoder].find(([, fn]) => fn.name === 'opendac_decode_core_fault_park');
  if (!fault || !entry || !byName(/^player_crash_park$/) || !calFault || !calPark) {
    throw new Error('missing linked crash entry symbols');
  }
  const entersCrash = (fn) => fn.edges.some((edge) => edge.target === entry[0]);
  if (!entersCrash(fault[1])) throw new Error('fault vector bypasses the crash entry');
  if (![...functions.values()].some((fn) => rustPanic.test(fn.name) && entersCrash(fn))) {
    throw new Error('no linked Rust panic handler branches to the crash entry');
  }

  const dispatch = entry[1].edges[0];
  const stackSwitch = entry[1].instructions.findIndex(([, insn]) => /^msr\s+msp,/.test(insn));
  const calBranch = entry[1].instructions.findIndex(([site, insn]) =>
    site === dispatch?.site && /^bne(?:\.[nw])?\s/.test(insn));
  if (worker) {
    if (stackSwitch < 0 || ![...decoder.values()].some((fn) =>
      rustPanic.test(fn.name) && fn.edges.some((edge) => edge.target === calFault[0]))) {
      throw new Error('expected separate Core A crash stack and CAL panic-to-fault branch');
    }
    for (const [address, fn] of decoder) {
      if (functions.has(address)) throw new Error('overlapping decoder and player code');
      functions.set(address, fn);
    }
  } else if (dispatch?.target !== calFault[0] || calBranch < 0 || stackSwitch <= calBranch) {
    throw new Error('crash entry must dispatch CAL before switching to the Core A stack');
  }
  const symbols = [...decoder.keys()];
  const [[, wait], [loopSite, loop]] = calPark[1].instructions;
  if (symbols[symbols.indexOf(calFault[0]) + 1] !== calPark[0]
      || calFault[1].edges.length || calFault[1].indirect
      || wait.trim() !== 'wfi' || !/^b(?:\.[nw])?\s/.test(loop)
      || !calPark[1].edges.some((edge) => edge.site === loopSite && edge.target === calPark[0])) {
    throw new Error('CAL fault handler must fall through to its terminal park');
  }

  const findings = [];
  let sites = 0;
  console.log(file);
  for (const fn of functions.values()) {
    if (unsupported.test(fn.name)) findings.push(`unexpected linked failure routine ${fn.name}`);
    for (const edge of fn.edges) {
      if (unsupported.test(edge.name)) findings.push(`unexpected target ${edge.name} at 0x${edge.site}`);
      if (fn.name !== edge.name && !rustPanic.test(fn.name) && rustPanic.test(edge.name)) {
        console.log(`  0x${edge.site} ${normalize(fn.name)} -> ${normalize(edge.name)}`);
        sites++;
      }
    }
  }

  const seen = new Set();
  const pending = [entry[0]];
  let indirect = 0;
  while (pending.length) {
    const address = pending.pop();
    if (seen.has(address)) continue;
    seen.add(address);
    const fn = functions.get(address);
    if (!fn) continue;
    indirect += fn.indirect;
    for (const edge of fn.edges) {
      if (rustPanic.test(edge.name)) {
        findings.push(`panic reachable from crash entry at 0x${edge.site} in ${fn.name}`);
      }
      pending.push(edge.target);
    }
  }

  console.log(`  ${sites} direct application panic sites, ${indirect} indirect calls in crash-path functions`);
  if (findings.length) throw new Error(findings.join('\n'));
}

try {
  const files = process.argv.slice(2);
  if (!files.length) throw new Error('usage: node scripts/audit-player-panics.mjs PLAYER_ELF [PLAYER_ELF ...]');
  const program = findObjdump();
  if (files[0] === '--split') {
    if (files.length !== 3) throw new Error('expected --split PLAYER_ELF CAL_ELF');
    audit(program, files[1], files[2]);
  } else {
    for (const file of files) audit(program, file);
  }
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
