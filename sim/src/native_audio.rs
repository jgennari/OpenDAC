//! CPAL output for Windows and Linux.
use crate::stream::{Block, FRAMES, Resampler};
use cpal::{
    Device, FromSample, SampleFormat, SizedSample, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use echolab::SAMPLE_RATE;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

fn normalized(sample: i16) -> f32 {
    f32::from(sample) / 32768.0
}

pub struct DesktopSound {
    _stream: cpal::Stream,
    failed: Arc<AtomicBool>,
}

impl DesktopSound {
    #[doc(hidden)]
    pub fn open_pcm(mut render: impl FnMut(&mut Block) + Send + 'static) -> Result<Self, String> {
        let mut resampler = Resampler::default();
        let mut block = [[0; 2]; FRAMES];
        let mut position = FRAMES;
        let render = move |rate| {
            resampler
                .frame(SAMPLE_RATE, rate, || {
                    if position == FRAMES {
                        render(&mut block);
                        position = 0;
                    }
                    let frame = block[position];
                    position += 1;
                    Some(frame.map(normalized))
                })
                .unwrap_or([0.0; 2])
        };
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default audio output device")?;
        let supported = device
            .default_output_config()
            .map_err(|err| format!("Cannot configure audio output: {err}"))?;
        let config = supported.config();
        let failed = Arc::new(AtomicBool::new(false));
        macro_rules! build {
            ($sample:ty) => {
                build_stream::<$sample>(&device, &config, failed.clone(), render)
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
            failed,
        })
    }

    pub fn running(&self) -> Result<bool, String> {
        if self.failed.load(Relaxed) {
            return Err("The audio device reported a stream error".into());
        }
        Ok(true)
    }
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: &StreamConfig,
    failed: Arc<AtomicBool>,
    mut render: impl FnMut(u32) -> [f32; 2] + Send + 'static,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            for frame in data.chunks_mut(channels) {
                let stereo = render(rate);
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
            failed.store(true, Relaxed);
        },
        None,
    )
}
