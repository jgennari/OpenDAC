//! Linked player metrics shared by simulator replays and distribution staging.

use crate::{memory, nano, sha256};
use opendac::nano_layout::{PAGE, PROCESS_STACK_BYTES, RX_BYTES, STACK_FLOOR, STACK_TOP};

pub const WORKLOAD: &str = "linked_irq_pause_back_and_same_boot_restart";
pub const MIN_STACK_FREE_BYTES: u32 = 256;
pub const MSP_BYTES: u32 = STACK_TOP - STACK_FLOOR;
pub const PSP_BYTES: u32 = PROCESS_STACK_BYTES;

#[derive(Debug, PartialEq, Eq)]
pub struct PlayerMetrics {
    pub elf_sha256: String,
    pub player_sha256: String,
    pub low_rx_free_bytes: u64,
    pub msp_peak_bytes: u32,
    pub psp_peak_bytes: u32,
}

impl PlayerMetrics {
    pub fn collect(elf: &[u8], msp: u32, psp: u32) -> Result<Self, String> {
        let profile = nano::PLAYER_PROFILE;
        let (_, low_rx_free_bytes) = memory::qualify_with_headroom(elf, profile)?;
        let metrics = Self {
            elf_sha256: sha256::digest(elf),
            player_sha256: sha256::digest(&crate::split::player_bin(elf)?),
            low_rx_free_bytes,
            msp_peak_bytes: msp,
            psp_peak_bytes: psp,
        };
        metrics.validate()?;
        Ok(metrics)
    }

    pub fn validate(&self) -> Result<(), String> {
        let minimum = memory::MIN_LOW_RX_FREE_BYTES;
        if !(minimum..u64::from(RX_BYTES - PAGE)).contains(&self.low_rx_free_bytes) {
            return Err(format!(
                "player invalid low RX headroom {} B (minimum {minimum} B)",
                self.low_rx_free_bytes
            ));
        }
        for (name, peak, capacity) in [
            ("MSP", self.msp_peak_bytes, MSP_BYTES),
            ("PSP", self.psp_peak_bytes, PSP_BYTES),
        ] {
            if !(1..=capacity - MIN_STACK_FREE_BYTES).contains(&peak) || !peak.is_multiple_of(4) {
                return Err(format!(
                    "player {name} peak {peak}/{capacity} B, requires an observed stack and {MIN_STACK_FREE_BYTES} B free"
                ));
            }
        }
        Ok(())
    }

    /// One intermediate record for the exact linked replay and image.
    pub fn record(&self) -> String {
        format!(
            "{WORKLOAD}\t{}\t{}\t{}\t{}\t{}\n",
            self.elf_sha256,
            self.player_sha256,
            self.low_rx_free_bytes,
            self.msp_peak_bytes,
            self.psp_peak_bytes,
        )
    }

    pub fn parse(record: &str) -> Result<Self, String> {
        let [workload, elf, rx, low_rx, msp, psp]: [&str; 6] = record
            .trim_end_matches('\n')
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "invalid linked player metrics record")?;
        let digest = |value: &str| {
            if value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit()) {
                Ok(value.to_owned())
            } else {
                Err("invalid linked player metrics SHA-256")
            }
        };
        if workload != WORKLOAD {
            return Err("unexpected linked player metrics workload".into());
        }
        Ok(Self {
            elf_sha256: digest(elf)?,
            player_sha256: digest(rx)?,
            low_rx_free_bytes: low_rx.parse().map_err(|_| "invalid low RX byte count")?,
            msp_peak_bytes: msp.parse().map_err(|_| "invalid MSP byte count")?,
            psp_peak_bytes: psp.parse().map_err(|_| "invalid PSP byte count")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_stack_and_low_rx_margins() {
        let mut metrics = PlayerMetrics {
            elf_sha256: "a".repeat(64),
            player_sha256: "b".repeat(64),
            low_rx_free_bytes: 4,
            msp_peak_bytes: MSP_BYTES - MIN_STACK_FREE_BYTES,
            psp_peak_bytes: PSP_BYTES - MIN_STACK_FREE_BYTES,
        };
        assert_eq!(PlayerMetrics::parse(&metrics.record()).unwrap(), metrics);
        assert!(PlayerMetrics::parse(&metrics.record().repeat(2)).is_err());
        assert!(metrics.validate().is_err());
        metrics.low_rx_free_bytes = u64::from(PAGE);
        assert!(metrics.validate().is_ok());
        metrics.msp_peak_bytes += 4;
        assert!(metrics.validate().is_err());
        metrics.msp_peak_bytes = 4;
        metrics.psp_peak_bytes = 0;
        assert!(metrics.validate().is_err());
        metrics.psp_peak_bytes = PSP_BYTES - MIN_STACK_FREE_BYTES + 4;
        assert!(metrics.validate().is_err());
    }
}
