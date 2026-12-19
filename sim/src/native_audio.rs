//! CPAL output for Windows and Linux.
use crate::{
    music_audio::decode::HEADER_BYTES,
    stream::{Block, FRAMES, Resampler, Stream},
};
use cpal::{
    Device, FromSample, SampleFormat, SizedSample, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use echolab::{SAMPLE_RATE, signal::Signal};
use std::{
    sync::{
        Arc,
        atomic::{
            AtomicBool, AtomicU32, AtomicU64,
            Ordering::{Acquire, Relaxed, Release},
        },
    },
    time::{Duration, Instant},
};

fn normalized(sample: i16) -> f32 {
    f32::from(sample) / 32768.0
}

#[derive(Debug)]
struct Status {
    started: Instant,
    drained_at_ns: AtomicU64,
    failed: AtomicBool,
    paused: AtomicBool,
    restart_gain: AtomicBool,
}

impl Status {
    fn active(&self) -> Result<bool, String> {
        if self.failed.load(Relaxed) {
            return Err("The audio device reported a stream error".into());
        }
        let deadline = self.drained_at_ns.load(Relaxed);
        Ok(deadline == 0 || self.started.elapsed().as_nanos() < u128::from(deadline))
    }
}

struct Output {
    _stream: cpal::Stream,
    status: Arc<Status>,
}

impl Output {
    fn open(
        render: impl FnMut(u32, &Status) -> Option<[f32; 2]> + Send + 'static,
    ) -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default audio output device")?;
        let supported = device
            .default_output_config()
            .map_err(|err| format!("Cannot configure audio output: {err}"))?;
        let config = supported.config();
        let status = Arc::new(Status {
            started: Instant::now(),
            drained_at_ns: AtomicU64::new(0),
            failed: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            restart_gain: AtomicBool::new(false),
        });
        macro_rules! build {
            ($sample:ty) => {
                build_stream::<$sample>(&device, &config, status.clone(), render)
            };
        }
        let stream = match supported.sample_format() {
            SampleFormat::I8 => build!(i8),
            SampleFormat::I16 => build!(i16),
            SampleFormat::I24 => build!(cpal::I24),
            SampleFormat::I32 => build!(i32),
            SampleFormat::I64 => build!(i64),
            SampleFormat::U8 => build!(u8),
            SampleFormat::U16 => build!(u16),
            SampleFormat::U32 => build!(u32),
            SampleFormat::U64 => build!(u64),
            SampleFormat::F32 => build!(f32),
            SampleFormat::F64 => build!(f64),
            format => return Err(format!("Unsupported audio sample format: {format:?}")),
        }
        .map_err(|err| format!("Cannot open audio output: {err}"))?;
        stream
            .play()
            .map_err(|err| format!("Cannot start audio output: {err}"))?;
        Ok(Self {
            _stream: stream,
            status,
        })
    }
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: &StreamConfig,
    status: Arc<Status>,
    mut render: impl FnMut(u32, &Status) -> Option<[f32; 2]> + Send + 'static,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    let errors = status.clone();
    device.build_output_stream(
        config,
        move |data: &mut [T], info| {
            let callback_time = status.started.elapsed();
            let paused = status.paused.load(Acquire);
            let mut drained = status.drained_at_ns.load(Relaxed) != 0;
            for (index, frame) in data.chunks_mut(channels).enumerate() {
                let stereo = if paused || drained {
                    [0.0; 2]
                } else if let Some(frame) = render(rate, &status) {
                    frame
                } else {
                    let timestamp = info.timestamp();
                    let latency = timestamp
                        .playback
                        .duration_since(&timestamp.callback)
                        .unwrap_or_default();
                    let tail = Duration::from_secs_f64(index as f64 / f64::from(rate));
                    let deadline = (callback_time + latency + tail).as_nanos() as u64;
                    status.drained_at_ns.store(deadline.max(1), Relaxed);
                    drained = true;
                    [0.0; 2]
                };
                if let [mono] = frame {
                    *mono = T::from_sample((stereo[0] + stereo[1]) * 0.5);
                } else {
                    frame[0] = T::from_sample(stereo[0]);
                    frame[1] = T::from_sample(stereo[1]);
                    frame[2..].fill(T::from_sample(0.0));
                }
            }
        },
        move |err| {
            eprintln!("Audio output: {err}");
            errors.failed.store(true, Relaxed);
        },
        None,
    )
}

pub struct DesktopSound {
    output: Output,
    hz: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
}

impl DesktopSound {
    #[doc(hidden)]
    pub fn open_pcm(mut render: impl FnMut(&mut Block) + Send + 'static) -> Result<Self, String> {
        let mut resampler = Resampler::default();
        let mut block = [[0; 2]; FRAMES];
        let mut position = FRAMES;
        let output = Output::open(move |rate, _| {
            resampler.frame(SAMPLE_RATE, rate, || {
                if position == FRAMES {
                    render(&mut block);
                    position = 0;
                }
                let frame = block[position];
                position += 1;
                Some(frame.map(normalized))
            })
        })?;
        Ok(Self {
            output,
            hz: Arc::new(AtomicU32::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn open(signal: Signal) -> Result<Self, String> {
        let mut stream = Stream::new(signal)?;
        let hz = Arc::new(AtomicU32::new(stream.frequency()));
        let stop = Arc::new(AtomicBool::new(false));
        let target = hz.clone();
        let stopped = stop.clone();
        let mut resampler = Resampler::default();
        let mut block: Block = [[0; 2]; FRAMES];
        let mut position = FRAMES;
        let mut more = true;
        let output = Output::open(move |rate, _| {
            resampler.frame(SAMPLE_RATE, rate, || {
                if position == FRAMES {
                    if !more {
                        return None;
                    }
                    more = stream.render(&mut block, target.load(Relaxed), stopped.load(Relaxed));
                    position = 0;
                }
                let frame = block[position];
                position += 1;
                Some(frame.map(normalized))
            })
        })?;
        Ok(Self { output, hz, stop })
    }

    pub fn set_frequency(&self, hz: u32) {
        self.hz.store(hz, Relaxed);
    }

    pub fn running(&self) -> Result<bool, String> {
        self.output.status.active()
    }

    pub fn fade_out(&self) {
        self.stop.store(true, Relaxed);
        let deadline = Instant::now() + Duration::from_millis(120);
        while matches!(self.running(), Ok(true)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

pub(crate) struct MusicPlayback {
    output: Output,
    gain: Arc<AtomicU32>,
    source_position: Arc<AtomicU32>,
    source_frames: u32,
    sample_rate: u32,
}

impl std::fmt::Debug for MusicPlayback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MusicPlayback")
            .field("status", &self.output.status)
            .finish_non_exhaustive()
    }
}

impl MusicPlayback {
    pub(crate) fn open(wav: Vec<u8>, gain: f32) -> Result<Self, String> {
        // PreparedMusic supplies a validated PCM WAV with a fixed-size header.
        let channels = usize::from(u16::from_le_bytes(wav[22..24].try_into().unwrap()));
        let sample_rate = u32::from_le_bytes(wav[24..28].try_into().unwrap());
        let source_frames = ((wav.len() - HEADER_BYTES) / (channels * 2)) as u32;
        let source_position = Arc::new(AtomicU32::new(0));
        let consumed = source_position.clone();
        let mut position = HEADER_BYTES;
        let mut resampler = Resampler::default();
        let mut level = 0.0;
        let gain = Arc::new(AtomicU32::new(gain.clamp(0.0, 1.0).to_bits()));
        let target = gain.clone();
        let output = Output::open(move |rate, status| {
            if status.restart_gain.swap(false, Relaxed) {
                level = 0.0;
            }
            let frame = resampler.frame(sample_rate, rate, || {
                let bytes = wav.get(position..position + channels * 2)?;
                position += bytes.len();
                consumed.store(((position - HEADER_BYTES) / (channels * 2)) as u32, Relaxed);
                let left = normalized(i16::from_le_bytes([bytes[0], bytes[1]]));
                let right = if channels == 2 {
                    normalized(i16::from_le_bytes([bytes[2], bytes[3]]))
                } else {
                    left
                };
                Some([left, right])
            })?;
            let target = f32::from_bits(target.load(Relaxed));
            let step = 25.0 / rate as f32;
            level += (target - level).clamp(-step, step);
            Some(frame.map(|sample| sample * level))
        })?;
        Ok(Self {
            output,
            gain,
            source_position,
            source_frames,
            sample_rate,
        })
    }

    pub(crate) fn pause(&mut self) -> Result<bool, String> {
        let active = self.output.status.active()?;
        if active {
            self.output.status.paused.store(true, Relaxed);
        }
        Ok(active)
    }

    pub(crate) fn resume(&mut self) -> Result<(), String> {
        self.output.status.active()?;
        if self.output.status.paused.load(Relaxed) {
            self.output.status.restart_gain.store(true, Relaxed);
            self.output.status.paused.store(false, Release);
        }
        Ok(())
    }

    pub(crate) fn running(&self) -> Result<bool, String> {
        Ok(self.output.status.active()? && !self.output.status.paused.load(Relaxed))
    }

    pub(crate) fn progress(&self) -> (u32, u32) {
        let ms = |frames| (u64::from(frames) * 1000 / u64::from(self.sample_rate)) as u32;
        (
            ms(self.source_position.load(Relaxed)),
            ms(self.source_frames),
        )
    }

    pub(crate) fn set_volume(&mut self, gain: f32) {
        self.gain.store(gain.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
}
