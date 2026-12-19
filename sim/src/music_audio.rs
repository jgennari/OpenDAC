use std::{path::Path, sync::atomic::AtomicBool};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
#[path = "music_decode.rs"]
pub(crate) mod decode;

/// Convert the native player or browser media clock to OLED timing.
#[cfg(any(target_os = "macos", target_arch = "wasm32", test))]
pub fn media_progress(position: f64, duration: f64) -> Option<(u32, u32)> {
    let ms = |seconds: f64| (seconds * 1000.0) as u32;
    position.is_finite().then(|| {
        let total = if duration.is_finite() {
            ms(duration)
        } else {
            0
        };
        (ms(position), total)
    })
}

/// Bounded PCM prepared away from the desktop UI thread.
pub struct PreparedMusic {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    wav: Vec<u8>,
}

/// A single music track. Opening a track starts playback.
#[derive(Debug)]
pub struct MusicAudio {
    #[cfg(target_os = "macos")]
    playback: mac::Playback<objc2::rc::Retained<objc2_avf_audio::AVAudioPlayer>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    playback: crate::native_audio::MusicPlayback,
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    _unavailable: (),
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
impl MusicAudio {
    pub fn pause(&mut self) -> Result<bool, String> {
        Err("Native music file playback is unavailable on this target".into())
    }

    pub fn resume(&mut self) -> Result<(), String> {
        Err("Native music file playback is unavailable on this target".into())
    }

    pub fn running(&self) -> Result<bool, String> {
        Ok(false)
    }

    pub fn progress(&self) -> Option<(u32, u32)> {
        None
    }

    pub fn set_volume(&mut self, _: f32) {}
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
impl PreparedMusic {
    pub fn read(_: &Path, _: &AtomicBool) -> Result<Self, String> {
        Err("Native music file playback is unavailable on this target".into())
    }

    pub fn start(self, _: f32) -> Result<MusicAudio, String> {
        Err("Native music file playback is unavailable on this target".into())
    }
}

impl MusicAudio {
    pub fn open(path: &Path) -> Result<Self, String> {
        PreparedMusic::read(path, &AtomicBool::new(false))?.start(0.25)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
impl PreparedMusic {
    pub fn read(path: &Path, cancelled: &AtomicBool) -> Result<Self, String> {
        Ok(Self {
            wav: decode::read_and_decode(path, cancelled)?,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl PreparedMusic {
    pub fn start(self, gain: f32) -> Result<MusicAudio, String> {
        Ok(MusicAudio {
            playback: crate::native_audio::MusicPlayback::open(self.wav, gain)?,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl MusicAudio {
    pub fn pause(&mut self) -> Result<bool, String> {
        self.playback.pause()
    }

    pub fn resume(&mut self) -> Result<(), String> {
        self.playback.resume()
    }

    pub fn running(&self) -> Result<bool, String> {
        self.playback.running()
    }

    pub fn progress(&self) -> Option<(u32, u32)> {
        Some(self.playback.progress())
    }

    pub fn set_volume(&mut self, gain: f32) {
        self.playback.set_volume(gain);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{MusicAudio, PreparedMusic};
    use objc2::{
        AnyThread,
        rc::{Retained, autoreleasepool},
    };
    use objc2_avf_audio::AVAudioPlayer;
    use objc2_foundation::NSData;

    fn native_player(wav: Vec<u8>) -> Result<Retained<AVAudioPlayer>, String> {
        let data = NSData::from_vec(wav);
        // The data contains a complete PCM WAV. AVAudioPlayer retains it.
        unsafe { AVAudioPlayer::initWithData_error(AVAudioPlayer::alloc(), &data) }
            .map_err(|err| err.localizedDescription().to_string())
    }

    impl PreparedMusic {
        pub fn start(self, gain: f32) -> Result<MusicAudio, String> {
            autoreleasepool(|_| {
                let playback = Playback::start_at(|| native_player(self.wav), gain)?;
                Ok(MusicAudio { playback })
            })
        }
    }

    impl MusicAudio {
        pub fn progress(&self) -> Option<(u32, u32)> {
            let player = &self.playback.player;
            // SAFETY: the retained player was initialized with a complete PCM WAV.
            let (position, duration) = unsafe { (player.currentTime(), player.duration()) };
            super::media_progress(position, duration)
        }

        pub fn set_volume(&mut self, gain: f32) {
            self.playback.set_volume(gain);
        }

        /// Returns false when playback has already ended.
        pub fn pause(&mut self) -> Result<bool, String> {
            Ok(self.playback.pause())
        }

        pub fn resume(&mut self) -> Result<(), String> {
            self.playback.resume()
        }

        /// Returns whether audio is playing. A paused or completed track returns false.
        pub fn running(&self) -> Result<bool, String> {
            Ok(self.playback.running())
        }
    }

    pub(super) trait Player {
        fn set_volume(&mut self, volume: f32);
        fn ramp_volume(&mut self, volume: f32);
        fn play(&mut self) -> bool;
        fn pause(&mut self);
        fn is_playing(&self) -> bool;
        fn stop(&mut self);
    }

    // The retained native player is used on the same thread as its owner.
    impl Player for Retained<AVAudioPlayer> {
        fn set_volume(&mut self, volume: f32) {
            unsafe { self.setVolume(volume) };
        }

        fn ramp_volume(&mut self, volume: f32) {
            unsafe { self.setVolume_fadeDuration(volume, 0.04) };
        }

        fn play(&mut self) -> bool {
            unsafe { AVAudioPlayer::play(self) }
        }

        fn pause(&mut self) {
            unsafe { AVAudioPlayer::pause(self) };
        }

        fn is_playing(&self) -> bool {
            unsafe { self.isPlaying() }
        }

        fn stop(&mut self) {
            unsafe { AVAudioPlayer::stop(self) };
        }
    }

    #[derive(Debug)]
    pub(super) struct Playback<P: Player> {
        player: P,
        paused: bool,
        volume: f32,
    }

    impl<P: Player> Playback<P> {
        #[cfg(test)]
        fn start(init: impl FnOnce() -> Result<P, String>) -> Result<Self, String> {
            Self::start_at(init, 0.25)
        }

        fn start_at(init: impl FnOnce() -> Result<P, String>, gain: f32) -> Result<Self, String> {
            let mut playback = Self {
                player: init().map_err(|err| format!("Cannot open music playback: {err}"))?,
                paused: false,
                volume: gain.clamp(0.0, 1.0),
            };
            playback.player.set_volume(0.0);
            if playback.player.play() {
                playback.player.ramp_volume(playback.volume);
                Ok(playback)
            } else {
                Err("Cannot start music playback".into())
            }
        }

        fn set_volume(&mut self, gain: f32) {
            let gain = gain.clamp(0.0, 1.0);
            if gain != self.volume {
                self.volume = gain;
                if !self.paused {
                    self.player.ramp_volume(gain);
                }
            }
        }

        fn pause(&mut self) -> bool {
            if self.running() {
                // The player owns its current playback position.
                self.player.pause();
                self.paused = true;
            }
            self.paused
        }

        fn resume(&mut self) -> Result<(), String> {
            if self.paused {
                // play() resumes the retained player's paused position.
                self.player.set_volume(0.0);
                if !self.player.play() {
                    return Err("Cannot resume music playback".into());
                }
                self.player.ramp_volume(self.volume);
                self.paused = false;
            }
            Ok(())
        }

        fn running(&self) -> bool {
            !self.paused && self.player.is_playing()
        }
    }

    impl<P: Player> Drop for Playback<P> {
        fn drop(&mut self) {
            // Stop before the retained player and its backing data are released.
            self.player.stop();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::decode::{HEADER_BYTES, MAX_PCM_BYTES, decode, tests::stereo_wav};
        use super::*;
        use std::{cell::RefCell, rc::Rc};

        #[derive(Debug, PartialEq)]
        enum Call {
            Volume(f32),
            Ramp(f32),
            Play,
            Pause,
            Stop,
        }

        #[derive(Debug, Default)]
        struct FakePlayer {
            calls: Rc<RefCell<Vec<Call>>>,
            playing: bool,
            reject_play: bool,
        }

        impl Player for FakePlayer {
            fn set_volume(&mut self, volume: f32) {
                self.calls.borrow_mut().push(Call::Volume(volume));
            }

            fn ramp_volume(&mut self, volume: f32) {
                self.calls.borrow_mut().push(Call::Ramp(volume));
            }

            fn play(&mut self) -> bool {
                self.calls.borrow_mut().push(Call::Play);
                self.playing = !self.reject_play;
                self.playing
            }

            fn pause(&mut self) {
                self.calls.borrow_mut().push(Call::Pause);
                self.playing = false;
            }

            fn is_playing(&self) -> bool {
                self.playing
            }

            fn stop(&mut self) {
                self.calls.borrow_mut().push(Call::Stop);
                self.playing = false;
            }
        }

        #[test]
        fn playback_pauses_resumes_and_observes_natural_completion() {
            let player = FakePlayer::default();
            let calls = Rc::clone(&player.calls);
            let mut playback = Playback::start(|| Ok(player)).unwrap();
            assert!(playback.running());
            assert!(playback.pause());
            assert!(!playback.running());
            assert!(playback.pause());
            playback.resume().unwrap();
            assert!(playback.running());
            playback.resume().unwrap();

            playback.player.playing = false;
            assert!(!playback.running());
            assert!(!playback.pause());
            playback.resume().unwrap();
            assert!(!playback.running());

            drop(playback);
            assert_eq!(
                *calls.borrow(),
                [
                    Call::Volume(0.0),
                    Call::Play,
                    Call::Ramp(0.25),
                    Call::Pause,
                    Call::Volume(0.0),
                    Call::Play,
                    Call::Ramp(0.25),
                    Call::Stop
                ]
            );
        }

        #[test]
        fn player_initialization_error_is_preserved() {
            let error = Playback::<FakePlayer>::start(|| Err("invalid data".into())).unwrap_err();
            assert_eq!(error, "Cannot open music playback: invalid data");
        }

        #[test]
        fn failed_start_stops_the_initialized_player() {
            let player = FakePlayer {
                reject_play: true,
                ..Default::default()
            };
            let calls = Rc::clone(&player.calls);
            assert_eq!(
                Playback::start(|| Ok(player)).unwrap_err(),
                "Cannot start music playback"
            );
            assert_eq!(*calls.borrow(), [Call::Volume(0.0), Call::Play, Call::Stop]);
        }

        #[test]
        fn failed_resume_leaves_playback_paused_for_retry() {
            let mut playback = Playback::start(|| Ok(FakePlayer::default())).unwrap();
            assert!(playback.pause());
            playback.player.reject_play = true;
            assert_eq!(
                playback.resume().unwrap_err(),
                "Cannot resume music playback"
            );
            assert!(!playback.running());
            assert!(playback.pause());

            playback.player.reject_play = false;
            playback.resume().unwrap();
            assert!(playback.running());
            assert_eq!(
                *playback.player.calls.borrow(),
                [
                    Call::Volume(0.0),
                    Call::Play,
                    Call::Ramp(0.25),
                    Call::Pause,
                    Call::Volume(0.0),
                    Call::Play,
                    Call::Volume(0.0),
                    Call::Play,
                    Call::Ramp(0.25)
                ]
            );
        }

        #[test]
        fn native_player_accepts_decoded_stereo_without_starting_output() {
            // 100 ms at 48 kHz, long enough for the native decoder to report duration.
            let mut wav = stereo_wav();
            let bytes = 4800u32 * 4;
            wav.resize(HEADER_BYTES + bytes as usize, 0);
            wav[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
            wav[40..44].copy_from_slice(&bytes.to_le_bytes());
            let decoded = decode(wav, MAX_PCM_BYTES).unwrap();
            autoreleasepool(|_| {
                let mut player = native_player(decoded).unwrap();
                assert!(!player.is_playing());
                player.set_volume(0.25);
                // SAFETY: the retained player is queried on its creation thread.
                unsafe {
                    assert_eq!(player.numberOfChannels(), 2);
                    assert!((player.duration() - 0.1).abs() < 1.0 / 48_000.0);
                    assert_eq!(player.volume(), 0.25);
                }
                player.stop();
                assert!(!player.is_playing());
            });
        }
    }
}

#[cfg(test)]
#[test]
fn media_clock_handles_unknown_and_long_durations() {
    assert_eq!(
        media_progress(3723.5, 10800.0),
        Some((3_723_500, 10_800_000))
    );
    assert_eq!(media_progress(1.0, f64::NAN), Some((1000, 0)));
    assert_eq!(media_progress(f64::NAN, 10.0), None);
}
