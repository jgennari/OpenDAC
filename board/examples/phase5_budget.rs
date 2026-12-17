//! Link-only Thumb layout probe and offline host decoder benchmark.
//! See docs/player-budget.md for the build and fixture commands.
#![allow(unexpected_cfgs)]
#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(all(not(target_os = "none"), not(phase5_codec)))]
fn main() {
    use echolab_board::{
        audio::Frame,
        wav::{ReadAt, WavReader},
    };
    use std::{hint::black_box, time::Instant};

    struct Slice<'a>(&'a [u8]);
    impl ReadAt for Slice<'_> {
        type Error = core::convert::Infallible;

        fn byte_len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error> {
            let tail = self.0.get(offset as usize..).unwrap_or_default();
            let count = dst.len().min(tail.len());
            dst[..count].copy_from_slice(&tail[..count]);
            Ok(count)
        }
    }

    let path = std::env::args_os()
        .nth(1)
        .expect("provide a 48 kHz stereo WAV");
    let input = std::fs::read(path).unwrap();
    let info = echolab::metadata::read_wave_info(input.len() as u64, |offset, dst| {
        Slice(&input).read_at(offset, dst)
    })
    .unwrap();
    println!("WAV INFO {:?}", info.tags());
    let mut runs = [std::time::Duration::ZERO; 7];
    let mut frames = 0;
    for duration in &mut runs {
        frames = 0;
        let start = Instant::now();
        let mut reader = WavReader::open(Slice(&input)).unwrap();
        let mut block: [Frame; 128] = [[0; 2]; 128];
        loop {
            let count = reader.read_frames(&mut block).unwrap();
            if count == 0 {
                break;
            }
            frames += count;
            black_box(&block[..count]);
        }
        *duration = start.elapsed();
    }
    runs.sort_unstable();
    let ms = runs[3].as_secs_f64() * 1_000.0;
    let speed = frames as f64 / 48_000.0 / runs[3].as_secs_f64();
    println!(
        "{} input B, {frames} frames, {ms:.3} ms median, {speed:.1}x realtime",
        input.len()
    );
}

#[cfg(target_os = "none")]
mod layout {
    use core::{hint::black_box, mem::size_of};
    use echolab::{
        metadata::{Index, InfoReader, WaveInfo},
        ui::{Framebuffer, Ui},
    };
    use echolab_board::{
        fat::{DirectoryCursor, Entry, Fat32, FileCursor},
        i2s::Buffers,
        library::{INDEX_TEXT_BYTES, INDEX_TRACKS, Player},
        stream::dma::{BLOCK_FRAMES, Block},
        wav::WavReader,
    };

    const MODELED_BYTES: usize = size_of::<Player>()
        + size_of::<Fat32<'static, ()>>()
        + size_of::<Ui>()
        + size_of::<Framebuffer>()
        + size_of::<[Block; 2]>()
        + size_of::<[[i16; 2]; BLOCK_FRAMES]>();
    const _: () = assert!(MODELED_BYTES <= 16 * 1024 - 512);

    #[allow(non_upper_case_globals)]
    mod types {
        use super::*;

        // Each ELF symbol's byte length is the Thumb layout of the named type.
        macro_rules! measure {
            ($($name:ident: $ty:ty),+ $(,)?) => {
                $(
                    #[unsafe(no_mangle)]
                    pub static $name: [u8; size_of::<$ty>()] = [0; size_of::<$ty>()];
                )+

                pub fn retain() {
                    $(black_box(&$name);)+
                }
            };
        }

        measure! {
            PlayerBytes: Player,
            ModeledPipelineBytes: [u8; MODELED_BYTES],
            IndexBytes: Index<INDEX_TRACKS, INDEX_TEXT_BYTES>,
            InfoReaderBytes: InfoReader,
            WaveInfoBytes: WaveInfo,
            UiBytes: Ui,
            FramebufferBytes: Framebuffer,
            DirectoryCursorBytes: DirectoryCursor,
            EntryBytes: Entry,
            FileCursorBytes: FileCursor,
            FatBytes: Fat32<'static, ()>,
            WavBytes: WavReader<&'static [u8]>,
            MockI2sBufferBytes: Buffers,
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn Reset() -> ! {
        types::retain();
        loop {
            core::hint::spin_loop();
        }
    }

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
        loop {
            core::hint::spin_loop();
        }
    }
}

#[cfg(all(not(target_os = "none"), phase5_codec))]
fn main() {
    codec::run();
}

#[cfg(all(not(target_os = "none"), phase5_codec))]
mod codec {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        hint::black_box,
        io::Cursor,
        sync::atomic::{AtomicUsize, Ordering::Relaxed},
        time::{Duration, Instant},
    };

    use symphonia::{
        core::{
            codecs::{audio::AudioDecoderOptions, registry::CodecRegistry},
            formats::{
                TrackType,
                probe::{Hint, Probe},
            },
            io::MediaSourceStream,
            meta::MetadataOptions,
        },
        default::{codecs, formats},
    };

    struct Meter;
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);

    // Count requested live Rust heap bytes. System allocator overhead, stacks,
    // source bytes and memory mapped by the OS are outside this measurement.
    unsafe impl GlobalAlloc for Meter {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: Forward the incoming allocation contract unchanged.
            let allocation = unsafe { System.alloc(layout) };
            if !allocation.is_null() {
                let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
                PEAK.fetch_max(live, Relaxed);
            }
            allocation
        }

        unsafe fn dealloc(&self, allocation: *mut u8, layout: Layout) {
            LIVE.fetch_sub(layout.size(), Relaxed);
            // SAFETY: The allocation and layout came from System.
            unsafe { System.dealloc(allocation, layout) };
        }
    }

    #[global_allocator]
    static ALLOCATOR: Meter = Meter;

    fn registries() -> (Probe, CodecRegistry) {
        let mut probe = Probe::new();
        let mut codecs = CodecRegistry::new();
        #[cfg(phase5_format = "wav")]
        {
            probe.register_format::<formats::WavReader<'_>>();
            codecs.register_audio_decoder::<codecs::PcmDecoder>();
        }
        #[cfg(phase5_format = "flac")]
        {
            probe.register_format::<formats::FlacReader<'_>>();
            codecs.register_audio_decoder::<codecs::FlacDecoder>();
        }
        #[cfg(phase5_format = "mp3")]
        {
            probe.register_format::<formats::MpaReader<'_>>();
            probe.register_metadata::<symphonia::default::meta::Id3v2Reader<'_>>();
            codecs.register_audio_decoder::<codecs::MpaDecoder>();
        }
        (probe, codecs)
    }

    fn decode(source: &'static [u8], scratch: &mut Vec<u8>, show_tags: bool) -> (usize, usize) {
        let (probe, codecs) = registries();
        let stream = MediaSourceStream::new(Box::new(Cursor::new(source)), Default::default());
        let metadata = MetadataOptions::default()
            .limit_visual_bytes(symphonia::core::common::Limit::Maximum(0));
        let mut format = probe
            .probe(&Hint::new(), stream, Default::default(), metadata)
            .unwrap();
        let track = format.default_track(TrackType::Audio).unwrap();
        let track_id = track.id;
        let params = track.codec_params.as_ref().unwrap().audio().unwrap();
        assert_eq!(params.sample_rate, Some(48_000));
        assert_eq!(params.channels.as_ref().unwrap().count(), 2);
        let mut decoder = codecs
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .unwrap();

        let mut frames = 0;
        let mut largest_packet = 0;
        while let Some(packet) = format.next_packet().unwrap() {
            if packet.track_id != track_id {
                continue;
            }
            let samples = decoder.decode(&packet).unwrap();
            largest_packet = largest_packet.max(samples.frames());
            frames += samples.frames();
            scratch.resize(samples.frames() * 4, 0);
            samples.copy_bytes_interleaved_as::<i16, _>(&mut *scratch);
            black_box(&scratch[..]);
        }
        if show_tags && let Some(revision) = format.metadata().current() {
            for tag in &revision.media.tags {
                println!("tag {:?} -> {:?}", tag.raw.key, tag.std);
            }
        }
        (frames, largest_packet)
    }

    pub fn run() {
        let file = std::env::args_os()
            .nth(1)
            .expect("provide a 48 kHz stereo fixture");
        let data = std::fs::read(file).unwrap().into_boxed_slice();
        let input: &'static [u8] = Box::leak(data);
        let (frames, largest_packet) = decode(input, &mut Vec::new(), true);
        let mut runs = [Duration::ZERO; 7];
        let mut peak = 0;
        for duration in &mut runs {
            let baseline = LIVE.load(Relaxed);
            PEAK.store(baseline, Relaxed);
            let start = Instant::now();
            assert_eq!(
                decode(input, &mut Vec::new(), false),
                (frames, largest_packet)
            );
            *duration = start.elapsed();
            peak = peak.max(PEAK.load(Relaxed) - baseline);
        }
        runs.sort_unstable();
        let ms = runs[3].as_secs_f64() * 1_000.0;
        let speed = frames as f64 / 48_000.0 / runs[3].as_secs_f64();
        println!(
            "{} input B, {frames} frames, {largest_packet} max frames/packet,              {ms:.3} ms median, {speed:.1}x realtime, {peak} B peak heap over baseline",
            input.len()
        );
    }
}
