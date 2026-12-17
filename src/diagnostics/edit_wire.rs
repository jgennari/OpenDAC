//! Commands for the muted transition diagnostic. A valid edit changes only
//! the producer. Published pairs and the immutable wall-time limit survive.
use super::{
    Case, Route, Wave,
    transition::{Action, Source},
};
use crate::live::Report;

pub fn action(data: &[u8]) -> Option<Action> {
    let (&cmd, args) = data.split_first()?;
    if cmd == 1 {
        let [w, r, attenuation, lo, hi, rest @ ..] = args else {
            return None;
        };
        if rest.iter().any(|&v| v != 0) {
            return None;
        }
        let wave = match w {
            1 => Wave::Sine,
            2 => Wave::Square,
            3 => Wave::Triangle,
            4 => Wave::Saw,
            _ => return None,
        };
        let route = match r {
            0 => Route::Stereo,
            1 => Route::Left,
            2 => Route::Right,
            3 => Route::Anti,
            _ => return None,
        };
        let case = Case {
            wave,
            route,
            attenuation: *attenuation,
            hz: u16::from_le_bytes([*lo, *hi]),
            ..Case::REFERENCE
        };
        return case.valid().then_some(Action::Edit(case));
    }
    if args.iter().any(|&v| v != 0) {
        return None;
    }
    match cmd {
        2 => Some(Action::Pause),
        3 => Some(Action::Resume),
        _ => None,
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub produced: u32,
    pub mode: u32,
    pub silent: u32,
}

impl Snapshot {
    pub fn capture(&mut self, source: &Source, produced: u32) {
        self.produced = produced;
        self.mode = source.mode();
        self.silent = source.silent();
    }
    pub fn reply(
        &self,
        req: &Report,
        queued: u32,
        hash: u32,
        active: Option<&mut Source>,
    ) -> Option<Report> {
        if req[..2] != [1, 15] {
            return None;
        }
        let accepted = if req[4..].iter().all(|&b| b == 0) {
            true
        } else {
            let command = action(&req[4..])?;
            active.is_some_and(|s| s.apply(command))
        };
        let mut out = [0; 64];
        out[..4].copy_from_slice(&req[..4]);
        out[1] = 0x8f;
        out[4..8].copy_from_slice(b"EDT1");
        for (dst, v) in out[8..].chunks_exact_mut(4).zip([
            u32::from(accepted),
            queued,
            self.produced,
            self.mode,
            self.silent,
            hash,
        ]) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_requires_a_valid_periodic_case_and_clean_padding() {
        let mut cmd = [1, 1, 0, 30, 0xe8, 3, 0];
        assert!(matches!(action(&cmd), Some(Action::Edit(_))));
        assert_eq!(action(&cmd[..5]), None);
        for (i, value) in [(1, 5), (2, 4), (3, 255), (6, 1)] {
            let original = cmd[i];
            cmd[i] = value;
            assert_eq!(action(&cmd), None);
            cmd[i] = original;
        }
    }

    #[test]
    fn snapshot_reports_pre_command_position_and_rejects_busy_or_idle_actions() {
        let mut req = [0; 64];
        req[..5].copy_from_slice(&[1, 15, 2, 3, 2]);
        let mut source = Source::new();
        let mut snapshot = Snapshot::default();
        snapshot.capture(&source, 256);
        assert_eq!(snapshot.reply(&req, 0, 0, None).unwrap()[8], 0);
        let reply = snapshot.reply(&req, 0, 0, Some(&mut source)).unwrap();
        assert_eq!(&reply[..9], b"\x01\x8f\x02\x03EDT1\x01");
        assert_eq!(&reply[16..20], &256u32.to_le_bytes());
        assert_eq!(&reply[20..], &[0; 44]);
        assert_eq!(source.mode(), 1);
        let busy = snapshot.reply(&req, 0, 0, Some(&mut source)).unwrap();
        assert_eq!(busy[8], 0);
    }
}
