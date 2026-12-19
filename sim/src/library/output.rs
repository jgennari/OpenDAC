#[cfg(not(target_arch = "wasm32"))]
use super::scan::Worker;
#[cfg(not(target_arch = "wasm32"))]
use echolab_sim::{MusicAudio, PreparedMusic};
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::TryRecvError;

pub trait MusicOutput: Sized {
    fn open(path: &Path, volume: u8) -> Result<Self, String>;
    fn pause(&mut self) -> Result<bool, String>;
    fn resume(&mut self) -> Result<(), String>;
    fn running(&self) -> Result<bool, String>;
    fn progress(&self) -> Option<(u32, u32)> {
        None
    }
    fn set_volume(&mut self, _: u8) {}
    fn service(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
enum Output {
    Preparing(Worker<Result<PreparedMusic, String>>),
    Prepared(Option<PreparedMusic>),
    Playing(MusicAudio),
}

#[cfg(not(target_arch = "wasm32"))]
pub struct DesktopOutput {
    output: Output,
    paused: bool,
    volume: u8,
}

#[cfg(not(target_arch = "wasm32"))]
impl MusicOutput for DesktopOutput {
    fn open(path: &Path, volume: u8) -> Result<Self, String> {
        let path = path.to_owned();
        let decoding = Worker::start(move |outbox, cancelled| {
            let prepared = PreparedMusic::read(&path, &cancelled);
            let _ = outbox.send(prepared);
        });
        Ok(Self {
            output: Output::Preparing(decoding),
            paused: false,
            volume,
        })
    }

    fn service(&mut self) -> Result<(), String> {
        if let Output::Preparing(worker) = &self.output {
            match worker.poll() {
                Ok(result) => self.output = Output::Prepared(Some(result?)),
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err("Music decoder stopped".into()),
            }
        }
        if !self.paused
            && let Output::Prepared(prepared) = &mut self.output
        {
            let gain = f32::from(self.volume) / 100.0;
            self.output = Output::Playing(prepared.take().unwrap().start(gain)?);
        }
        Ok(())
    }

    fn pause(&mut self) -> Result<bool, String> {
        self.paused = match &mut self.output {
            Output::Playing(audio) => audio.pause()?,
            _ => true,
        };
        Ok(self.paused)
    }

    fn resume(&mut self) -> Result<(), String> {
        self.paused = false;
        if let Output::Playing(audio) = &mut self.output {
            audio.resume()?;
        }
        Ok(())
    }

    fn running(&self) -> Result<bool, String> {
        match &self.output {
            Output::Playing(audio) => audio.running(),
            _ => Ok(!self.paused),
        }
    }

    fn progress(&self) -> Option<(u32, u32)> {
        match &self.output {
            Output::Playing(audio) => audio.progress(),
            _ => None,
        }
    }

    fn set_volume(&mut self, volume: u8) {
        self.volume = volume;
        if let Output::Playing(audio) = &mut self.output {
            audio.set_volume(f32::from(volume) / 100.0);
        }
    }
}

/// Headless transport previews never instantiate the system audio backend.
pub struct Preview {
    pub active: bool,
}

impl MusicOutput for Preview {
    fn open(path: &Path, _: u8) -> Result<Self, String> {
        if !path.symlink_metadata().is_ok_and(|info| info.is_file()) {
            return Err("Track unavailable".into());
        }
        Ok(Self { active: true })
    }
    fn pause(&mut self) -> Result<bool, String> {
        Ok(std::mem::replace(&mut self.active, false))
    }
    fn resume(&mut self) -> Result<(), String> {
        self.active = true;
        Ok(())
    }
    fn running(&self) -> Result<bool, String> {
        Ok(self.active)
    }
}
