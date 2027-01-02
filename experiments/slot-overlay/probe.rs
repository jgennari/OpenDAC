//! Read-only qualification of known primary sectors. This binary has no
//! module entry path and never interprets bytes from the card as code.
use super::{Bus, HEADER, PrimarySlot, publish};

include!(concat!(env!("OVERLAY_DIR"), "/samples.rs"));
const EXPECTED: &[u8; SECTORS.len() * 512] =
    include_bytes!(concat!(env!("OVERLAY_DIR"), "/samples.bin"));

pub fn check(slot: &mut PrimarySlot<Bus>, scratch: &mut [u8; 512]) -> Result<(), u32> {
    // Sample in both directions to exercise re-addressing on a warm card.
    let expected = |i: usize| &EXPECTED[i * 512..][..512];
    if expected(0) != HEADER {
        return Err(8);
    }
    for pass in 0..2 {
        for offset in 0..SECTORS.len() {
            let i = if pass == 0 {
                offset
            } else {
                SECTORS.len() - 1 - offset
            };
            let sector = SECTORS[i];
            publish(1, sector);
            slot.read_sector(sector, scratch).map_err(|_| 3u32)?;
            if scratch != expected(i) {
                return Err(4);
            }
            publish(2, (pass * SECTORS.len() + offset + 1) as u32);
        }
    }
    Ok(())
}
