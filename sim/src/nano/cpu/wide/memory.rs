use super::super::{Access, Bus, Cpu, Multiple, PC};

impl Cpu {
    pub(super) fn single_wide(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        first: u16,
        second: u16,
    ) -> Result<(), String> {
        let rn = usize::from(first & 15);
        let rt = usize::from(second >> 12);
        let load = first & 0x10 != 0;
        let signed = first & 0x100 != 0;
        let size = match (first >> 5) & 3 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => return Err("unsupported single transfer size".into()),
        };
        if rt == PC && load && size != 4 {
            return Ok(()); // Preload hint.
        }
        let access = Access { load, size, signed };
        let base = self.reg(rn, address);
        let imm12 = u32::from(second & 0xfff);
        let add = first & 0x80 != 0;
        let mut writeback = None;
        let location = if load && rn == PC {
            let aligned = base & !3;
            if add {
                aligned.wrapping_add(imm12)
            } else {
                aligned.wrapping_sub(imm12)
            }
        } else if add {
            base.wrapping_add(imm12)
        } else if second & 0x800 == 0 {
            let rm = usize::from(second & 15);
            let offset = self.reg(rm, address) << ((second >> 4) & 3);
            base.wrapping_add(offset)
        } else {
            let offset = u32::from(second & 0xff);
            let indexed = if second & 0x200 != 0 {
                base.wrapping_add(offset)
            } else {
                base.wrapping_sub(offset)
            };
            if second & 0x100 != 0 {
                writeback = Some(indexed);
            }
            if second & 0x400 != 0 { indexed } else { base }
        };
        // Exception return can switch the active stack pointer.
        if rt == PC
            && let Some(updated) = writeback.take()
        {
            self.set(rn, updated);
        }
        self.transfer(bus, access, rt, location, address)?;
        if let Some(updated) = writeback {
            self.set(rn, updated);
        }
        Ok(())
    }

    pub(super) fn memory_wide(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        first: u16,
        second: u16,
    ) -> Result<(), String> {
        let rn = usize::from(first & 15);
        let rt = usize::from(second >> 12);
        let rt2 = usize::from((second >> 8) & 15);
        let base = self.reg(rn, address);
        let load = first & 0x10 != 0;
        if first & 0x40 == 0 {
            if first & 0x0180 == 0x0080 || first & 0x0180 == 0x0100 {
                return self.multiple(
                    bus,
                    address,
                    rn,
                    second,
                    Multiple {
                        load,
                        descending: first & 0x0100 != 0,
                        writeback: first & 0x20 != 0,
                    },
                );
            }
            return Err("unsupported multiple transfer".into());
        }
        if first & 0x0120 != 0 {
            let base = if rn == PC { base & !3 } else { base };
            let offset = u32::from(second & 0xff) * 4;
            let indexed = if first & 0x80 != 0 {
                base.wrapping_add(offset)
            } else {
                base.wrapping_sub(offset)
            };
            let location = if first & 0x100 != 0 { indexed } else { base };
            let access = Access::new(load, 4);
            self.transfer(bus, access, rt, location, address)?;
            self.transfer(bus, access, rt2, location.wrapping_add(4), address)?;
            if first & 0x20 != 0 {
                self.set(rn, indexed);
            }
            return Ok(());
        }
        if first & 0xfff0 == 0xe8d0 && second & 0xffe0 == 0xf000 {
            let halfword = second & 0x10 != 0;
            let size = if halfword { 2 } else { 1 };
            let index = self.reg(usize::from(second & 15), address);
            let entry = bus.read(base.wrapping_add(index.wrapping_mul(size)), size)?;
            self.set(
                PC,
                self.reg(PC, address).wrapping_add(entry.wrapping_mul(2)),
            );
            return Ok(());
        }
        let (location, size, status) = if first & 0x80 == 0 {
            (base.wrapping_add(u32::from(second & 0xff) * 4), 4, rt2)
        } else {
            let size = match (second >> 4) & 15 {
                4 => 1,
                5 => 2,
                _ => return Err("unsupported exclusive transfer".into()),
            };
            (base, size, usize::from(second & 15))
        };
        if load {
            self.transfer(bus, Access::new(true, size), rt, location, address)?;
            self.exclusive = Some((location, size));
            bus.exclusive_load(location, size);
        } else {
            let local = self.exclusive.take() == Some((location, size));
            let reserved = bus.exclusive_store(location, size);
            let success = local && reserved;
            if success {
                self.transfer(bus, Access::new(false, size), rt, location, address)?;
            }
            self.set(status, u32::from(!success));
        }
        Ok(())
    }
}
