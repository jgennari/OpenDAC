use super::display::{
    FrameRead, INVALID_REPLY, REPLY_ATTEMPTS, REPLY_DELAY, input_ack, status_fields,
};
use opendac::device_protocol::{
    Command, FRAME_LEN, PAGE_COUNT, REPORT_LEN, Reply, Report, framebuffer, reply, request,
};
use opendac::ui::{Event, Framebuffer};
use std::{fmt::Write, time::Duration};

use opendac::device_protocol::diagnostic::{self, Diagnostics};

const DIAGNOSTIC_STATUS_REPLY: u8 = 0x84;
const LOADER_ACK: u8 = 0x85;

pub(super) trait Transport {
    fn set_report(&self, report: &Report) -> Result<(), &'static str>;
    fn get_report(&self) -> Result<Report, &'static str>;
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Health {
    dac_id: Option<[u8; 3]>,
    checksum: u32,
    flags: u8,
    uptime_ms: u32,
}

impl Health {
    pub(super) fn json(&self) -> String {
        let dac_id = match self.dac_id {
            Some([a, b, c]) => format!("[{a},{b},{c}]"),
            None => String::from("null"),
        };
        format!(
            "{{\"dac_id\":{dac_id},\"checksum\":{},\"flags\":{},\"uptime_ms\":{}}}",
            self.checksum, self.flags, self.uptime_ms
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SizeReport {
    checksum: u32,
    code: u32,
    ram: u32,
}

impl SizeReport {
    pub(super) fn json(&self) -> String {
        format!(
            r#"{{"checksum":{},"code":{},"ram":{}}}"#,
            self.checksum, self.code, self.ram
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct DmaSnapshot {
    pages: [[u32; 13]; 3],
}

impl DmaSnapshot {
    pub(super) fn json(&self) -> String {
        const FIELDS: [&str; 29] = [
            "gate1",
            "gate7",
            "gate8",
            "reset0",
            "reset1",
            "iser",
            "ispr",
            "iabr",
            "icsr",
            "dmacr",
            "intcr",
            "intsr",
            "xfer",
            "cfg",
            "chen",
            "raw_tfr",
            "raw_block",
            "raw_src",
            "raw_dst",
            "raw_err",
            "mask_tfr",
            "mask_block",
            "mask_src",
            "mask_dst",
            "mask_err",
            "status",
            "iser1",
            "ispr1",
            "iabr1",
        ];
        let mut json = String::from("{");
        for (index, (field, value)) in FIELDS
            .into_iter()
            .zip(self.pages.iter().flatten())
            .enumerate()
        {
            if index != 0 {
                json.push(',');
            }
            write!(json, r#""{field}":{value}"#).unwrap();
        }
        json.push('}');
        json
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct DacSnapshot {
    uptime_ms: u32,
    counters: [u32; 14],
}

impl DacSnapshot {
    pub(super) fn json(&self) -> String {
        // The DAC1 payload words stay in wire order for the host qualifier.
        format!(
            r#"{{"tag":"DAC1","uptimeMs":{},"counters":{:?}}}"#,
            self.uptime_ms, self.counters
        )
    }
}

pub(super) struct Session<T> {
    transport: T,
    next_sequence: u16,
    displayed_revision: Option<u32>,
}

impl<T: Transport> Session<T> {
    pub(super) fn new(transport: T, sequence: u16) -> Self {
        Self {
            transport,
            next_sequence: sequence,
            displayed_revision: None,
        }
    }

    pub(super) fn next_sequence(&self) -> u16 {
        self.next_sequence
    }

    fn exchange(&mut self, command: Command) -> Result<Reply, &'static str> {
        self.exchange_report(|seq| request(seq, command), reply)
    }

    /// Read the boot proof from a saved image in the pinned deployment chain.
    pub(super) fn size(&mut self) -> Result<SizeReport, &'static str> {
        self.exchange_report(
            |seq| {
                let mut report = [0; REPORT_LEN];
                let [lo, hi] = seq.to_le_bytes();
                report[..4].copy_from_slice(&[1, 0x0c, lo, hi]);
                report
            },
            |report, seq| {
                let [lo, hi] = seq.to_le_bytes();
                if report[..4] != [1, 0x8c, lo, hi]
                    || &report[4..8] != b"RX64"
                    || report[20..].iter().any(|&byte| byte != 0)
                {
                    return None;
                }
                Some(SizeReport {
                    checksum: u32::from_le_bytes(report[8..12].try_into().unwrap()),
                    code: u32::from_le_bytes(report[12..16].try_into().unwrap()),
                    ram: u32::from_le_bytes(report[16..20].try_into().unwrap()),
                })
            },
        )
    }

    /// Read the DMA monitor in the pinned deployment chain.
    pub(super) fn dma_snapshot(&mut self) -> Result<DmaSnapshot, &'static str> {
        let mut pages = [[0; 13]; 3];
        for (page, words) in (0u8..3).zip(&mut pages) {
            *words = self.exchange_report(
                |seq| {
                    let mut report = [0; REPORT_LEN];
                    let [lo, hi] = seq.to_le_bytes();
                    report[..5].copy_from_slice(&[1, 16, lo, hi, page]);
                    report
                },
                |report, seq| {
                    let [lo, hi] = seq.to_le_bytes();
                    if report[..4] != [1, 0x90, lo, hi]
                        || &report[4..8] != b"DMA1"
                        || report[8..12] != u32::from(page).to_le_bytes()
                        || (page == 2 && report[24..].iter().any(|&byte| byte != 0))
                    {
                        return None;
                    }
                    let mut values = [0; 13];
                    for (value, bytes) in values.iter_mut().zip(report[12..].chunks_exact(4)) {
                        *value = u32::from_le_bytes(bytes.try_into().unwrap());
                    }
                    Some(values)
                },
            )?;
        }
        Ok(DmaSnapshot { pages })
    }

    pub(super) fn dac_snapshot(&mut self) -> Result<DacSnapshot, &'static str> {
        let uptime_ms = self.diagnostics()?.uptime_ms;
        let counters = self.exchange_report(
            |seq| {
                let mut report = [0; REPORT_LEN];
                let [lo, hi] = seq.to_le_bytes();
                report[..4].copy_from_slice(&[1, 0x24, lo, hi]);
                report
            },
            |report, seq| {
                let [lo, hi] = seq.to_le_bytes();
                if report[..4] != [1, 0xa4, lo, hi] || &report[4..8] != b"DAC1" {
                    return None;
                }
                let mut counters = [0; 14];
                for (counter, bytes) in counters.iter_mut().zip(report[8..].chunks_exact(4)) {
                    *counter = u32::from_le_bytes(bytes.try_into().unwrap());
                }
                Some(counters)
            },
        )?;
        Ok(DacSnapshot {
            uptime_ms,
            counters,
        })
    }

    pub(super) fn exchange_report<R>(
        &mut self,
        encode: impl FnOnce(u16) -> Report,
        decode: impl Fn(&Report, u16) -> Option<R>,
    ) -> Result<R, &'static str> {
        let sequence = self.next_sequence;
        self.next_sequence = sequence.wrapping_add(1);
        self.transport.set_report(&encode(sequence))?;
        // The firmware may still be preparing its reply when the first GET arrives.
        // Retrying only GET ensures an input with an uncertain outcome is never replayed.
        for attempt in 0..REPLY_ATTEMPTS {
            if attempt != 0 {
                std::thread::sleep(REPLY_DELAY);
            }
            if let Some(response) = decode(&self.transport.get_report()?, sequence) {
                return Ok(response);
            }
        }
        Err(INVALID_REPLY)
    }

    pub(super) fn diagnostics(&mut self) -> Result<Diagnostics, &'static str> {
        self.exchange_report(diagnostic::request, |report, seq| {
            if report[1] == DIAGNOSTIC_STATUS_REPLY {
                diagnostic::decode(report, seq)
            } else {
                None
            }
        })
    }

    pub(super) fn loader(&mut self) -> Result<(), &'static str> {
        self.diagnostics()?;
        self.exchange_report(diagnostic::loader_request, |report, seq| {
            if report[1] == LOADER_ACK {
                diagnostic::decode(report, seq).map(|_| ())
            } else {
                None
            }
        })
        .map_err(|_| "OpenDAC Nano did not acknowledge the loader request")
    }

    pub(super) fn input(&mut self, event: Event) -> Result<(), &'static str> {
        input_ack(self.exchange(Command::Input(event))?)
    }

    pub(super) fn health(&mut self) -> Result<Health, &'static str> {
        let first = self.diagnostics()?;
        std::thread::sleep(Duration::from_millis(100));
        let (revision, flags) = self.status()?;
        let bytes = self
            .read_frame(revision)?
            .ok_or("OpenDAC Nano display changed during the health check")?;
        let last = self.diagnostics()?;
        if last.uptime_ms <= first.uptime_ms {
            return Err("OpenDAC Nano uptime did not increase");
        }
        if (last.revision, last.flags) != (revision, flags) {
            return Err("OpenDAC Nano diagnostics did not match the display snapshot");
        }
        let checksum = bytes.iter().fold(0x811c9dc5u32, |hash, &byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
        });
        Ok(Health {
            dac_id: last.dac_id,
            checksum,
            flags,
            uptime_ms: last.uptime_ms,
        })
    }

    pub(super) fn refresh(&mut self) -> Result<(u8, Option<Framebuffer>), &'static str> {
        let (revision, flags) = self.status()?;
        if self.displayed_revision == Some(revision) {
            return Ok((flags, None));
        }
        let frame = self.read_frame(revision)?.map(|bytes| {
            self.displayed_revision = Some(revision);
            framebuffer(&bytes)
        });
        Ok((flags, frame))
    }

    fn status(&mut self) -> Result<(u32, u8), &'static str> {
        status_fields(self.exchange(Command::Status)?)
    }

    fn read_frame(&mut self, revision: u32) -> Result<Option<[u8; FRAME_LEN]>, &'static str> {
        let mut frame = FrameRead::new(revision);
        for index in 0..PAGE_COUNT {
            if !frame.push(index, self.exchange(Command::Page(index))?)? {
                return Ok(None);
            }
        }
        Ok(Some(frame.bytes))
    }
}

#[cfg(test)]
mod tests;
