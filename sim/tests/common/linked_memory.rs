//! Execute the linked Cortex-M3 memory entry points in isolation.
use opendac::nano_layout::Target;
use opendac_thumb::{Bus, Cpu};
use opendac_xtask::elf::{Elf, PT_LOAD, SHN_UNDEF};

const RAM: u32 = 0x2000_0000;
const DATA_BYTES: usize = 768;
const STACK_BYTES: usize = 64;
const SP: u32 = RAM + (DATA_BYTES + STACK_BYTES) as u32;
const RETURN: u32 = 0x1000_0000;

struct Memory<'a> {
    code: &'a [u8],
    code_base: u32,
    data: [u8; DATA_BYTES + STACK_BYTES],
}

impl Bus for Memory<'_> {
    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        let (bytes, base) = if address >= RAM {
            (&self.data[..], RAM)
        } else {
            (self.code, self.code_base)
        };
        let start = address
            .checked_sub(base)
            .ok_or_else(|| format!("read below mapped memory at {address:#x}"))?
            as usize;
        let range = bytes
            .get(start..start + size as usize)
            .ok_or_else(|| format!("read outside mapped memory at {address:#x}"))?;
        let mut word = [0; 4];
        word[..range.len()].copy_from_slice(range);
        Ok(u32::from_le_bytes(word))
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        let start = address
            .checked_sub(RAM)
            .ok_or_else(|| format!("write outside RAM at {address:#x}"))?
            as usize;
        self.data
            .get_mut(start..start + size as usize)
            .ok_or_else(|| format!("write outside RAM at {address:#x}"))?
            .copy_from_slice(&value.to_le_bytes()[..size as usize]);
        Ok(())
    }
}

fn check(memory: &mut Memory<'_>, entry: u32, src: usize, dst: usize, len: usize) {
    let context = format!("entry {entry:#x}, src {src}, dst {dst}, len {len}");
    for (i, byte) in memory.data.iter_mut().enumerate() {
        *byte = (i.wrapping_mul(73) ^ (i >> 3) ^ (i >> 8)) as u8;
    }
    let mut expected = memory.data[..DATA_BYTES].to_vec();
    expected.copy_within(src..src + len, dst);

    let mut cpu = Cpu::new(SP, entry);
    cpu.write_register(0, RAM + dst as u32);
    cpu.write_register(1, RAM + src as u32);
    cpu.write_register(2, len as u32);
    cpu.write_register(14, RETURN | 1);
    for register in 4..=11 {
        cpu.write_register(register, 0x9abc_de00 + register as u32);
    }
    for _ in 0..(64 + len * 8) {
        if cpu.pc() == RETURN {
            break;
        }
        cpu.step(memory)
            .unwrap_or_else(|error| panic!("{context}: {error}"));
    }

    assert_eq!(cpu.pc(), RETURN, "{context}: did not return");
    assert_eq!(cpu.register(0), RAM + dst as u32, "{context}: result");
    assert_eq!(cpu.register(13), SP, "{context}: stack balance");
    for register in 4..=11 {
        assert_eq!(
            cpu.register(register),
            0x9abc_de00 + register as u32,
            "{context}: callee-saved r{register}"
        );
    }
    if let Some(index) = memory.data.iter().zip(&expected).position(|(a, b)| a != b) {
        panic!(
            "{context}: byte {index} is {:#04x}, expected {:#04x}",
            memory.data[index], expected[index]
        );
    }
}

#[test]
#[ignore = "requires the linked, unstripped player ELF"]
fn linked_cortex_m3_memory_routines() {
    let bytes = super::player_elf();
    // Raw RX imports have no symbol table. The linked CI and distribution
    // checks supply the original ELF.
    if !bytes.starts_with(b"\x7fELF") {
        eprintln!("skipping linked memory entry points for raw RX");
        return;
    }
    let (_, rx_size) = super::load_segment(&bytes);
    if rx_size == Target::Hardware.rx_bytes() as usize {
        eprintln!("skipping Virtual Nano compact memory entry points for the hardware ELF");
        return;
    }
    assert_eq!(rx_size, Target::Virtual.rx_bytes() as usize);
    let elf = Elf::parse(&bytes).unwrap();
    let symbol = |name| {
        let symbols = elf.symbols_named(name);
        assert_eq!(symbols.len(), 1, "expected one {name} symbol");
        let symbol = symbols[0];
        assert_ne!(symbol.shndx, SHN_UNDEF, "{name} is undefined");
        assert_eq!(symbol.value & 1, 1, "{name} is not a Thumb entry");
        symbol.value
    };
    let memcpy = symbol("memcpy");
    let memmove = symbol("memmove");
    for (entry, aliases) in [
        (
            memcpy,
            ["__aeabi_memcpy", "__aeabi_memcpy4", "__aeabi_memcpy8"],
        ),
        (
            memmove,
            ["__aeabi_memmove", "__aeabi_memmove4", "__aeabi_memmove8"],
        ),
    ] {
        for alias in aliases {
            assert_eq!(symbol(alias), entry, "unexpected {alias} entry");
        }
    }
    let segment = elf
        .segments
        .iter()
        .find(|segment| {
            segment.kind == PT_LOAD
                && [memcpy, memmove].into_iter().all(|entry| {
                    (segment.vaddr..segment.vaddr + segment.filesz).contains(&(entry & !1))
                })
        })
        .expect("memory routines must be in a file-backed load segment");
    let mut memory = Memory {
        code: elf.segment_data(segment).unwrap(),
        code_base: segment.vaddr,
        data: [0; DATA_BYTES + STACK_BYTES],
    };
    for len in (0..=36).chain([63, 64, 65, 127, 128, 129, 255, 256, 257]) {
        for src_align in 0..8 {
            for dst_align in 0..8 {
                let src = 32 + src_align;
                let dst = 384 + dst_align;
                check(&mut memory, memcpy, src, dst, len);
                check(&mut memory, memcpy, dst, src, len);
                check(&mut memory, memmove, src, dst, len);
                check(&mut memory, memmove, dst, src, len);
            }
            let src = 64 + src_align;
            check(&mut memory, memmove, src, src, len);
            for gap in [1, 2, 3, 4, 5, 7, 8, 15, 16, 17, 31, 32] {
                check(&mut memory, memmove, src, src + gap, len);
                check(&mut memory, memmove, src + gap, src, len);
            }
        }
    }
}
