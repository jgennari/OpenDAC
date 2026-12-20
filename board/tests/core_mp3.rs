#![cfg(feature = "live-player")]

use echolab_board::decode_core::mp3::{CoreMp3, HeaderProbe, OutputPolicy};
use echolab_board::decode_core::{
    DecodePoll, Decoder, Fault, INPUT_BYTES, Mailbox, PCM_FRAMES, Status, Stereo,
};
use echolab_board::mp3::{self, Workspace};

const PULSE: &[u8] = include_bytes!("fixtures/mp3-pulse.mp3");
const MONO: &[u8] = include_bytes!("fixtures/mp3-mono.mp3");
const CRC: &[u8] = include_bytes!("fixtures/mp3-crc-192.mp3");

fn start(file: &[u8]) -> u32 {
    mp3::audio_start(&file[..file.len().min(512)], file.len() as u32).unwrap()
}

fn probe(file: &[u8]) -> u32 {
    let offset = start(file);
    let mut probe = HeaderProbe::new(offset, file.len() as u32);
    for i in 0..4 {
        let mut request = None;
        assert_eq!(
            probe.poll(|at, dst| {
                request = Some((at, dst.len()));
                Ok(0)
            }),
            Ok(None)
        );
        let read = probe.poll(|at, dst| {
            assert_eq!(request, Some((at, dst.len())));
            assert_eq!((at, dst.len()), (offset + i, 4 - i as usize));
            dst[0] = file[at as usize];
            Ok(1)
        });
        if i == 3 {
            return read.unwrap().unwrap();
        }
        assert_eq!(read, Ok(None));
    }
    unreachable!()
}

fn mailbox_decode(
    file: &[u8],
    rate: u32,
    policy: OutputPolicy,
    read_limit: usize,
) -> (Status, Vec<Stereo>, u64, Option<u64>) {
    let mut work = Box::new(Workspace::EMPTY);
    let mut mailbox = Mailbox::new();
    let size = file.len() as u32;
    let mut decoder = CoreMp3::new(start(file), size, rate, policy, &mut work).unwrap();
    assert_eq!(
        decoder.output_hz(),
        if policy == OutputPolicy::Native {
            rate
        } else {
            48_000
        }
    );
    let (mut client, mut worker) = mailbox.split(size);
    let mut pcm = Vec::new();
    let mut request = None;
    let mut held = None;
    for i in 0..100_000 {
        worker.poll(&mut decoder);
        client.poll_input(|at, dst| {
            assert!((1..=INPUT_BYTES).contains(&dst.len()));
            let key = (at, dst.len());
            if let Some(pending) = request.take() {
                assert_eq!(key, pending);
                let count = dst.len().min(read_limit);
                let at = at as usize;
                dst[..count].copy_from_slice(&file[at..at + count]);
                Ok::<_, Fault>(count)
            } else {
                request = Some(key);
                Ok(0)
            }
        });
        if i % 5 == 0 && held.is_none() {
            client.poll_pcm(|frames| {
                held = Some(frames.to_vec());
                false
            });
        } else {
            client.poll_pcm(|frames| {
                assert!((1..=PCM_FRAMES).contains(&frames.len()));
                if let Some(previous) = held.take() {
                    assert_eq!(frames, previous);
                }
                pcm.extend_from_slice(frames);
                true
            });
        }
        if client.status().is_terminal() {
            while client.poll_pcm(|frames| {
                if let Some(previous) = held.take() {
                    assert_eq!(frames, previous);
                }
                pcm.extend_from_slice(frames);
                true
            }) {}
            assert!(request.is_none() && held.is_none());
            return (
                client.status(),
                pcm,
                decoder.decoded_native_frames(),
                decoder.expected_native_frames(),
            );
        }
    }
    panic!("mailbox did not terminate");
}

fn raw_pv_mpeg1_stereo(mut file: &[u8], sample_rate: u32) -> Vec<Stereo> {
    // Exercise the vendor PCM directly. Chunking, tag skipping, stereo layout
    // and trim are deliberately calculated outside the Rust streaming decoder.
    use std::ffi::c_void;
    #[repr(align(8))]
    struct State([u8; 24_000]);
    unsafe extern "C" {
        fn nano_mp3_reset(state: *mut u8);
        fn nano_mp3_decode(
            state: *mut u8,
            input: *const u8,
            bytes: u32,
            pcm: *mut i16,
            service: extern "C" fn(*mut c_void),
            context: *mut c_void,
            period: u32,
        ) -> u32;
    }
    extern "C" fn noop(_: *mut c_void) {}
    let mut state = Box::new(State([0; 24_000]));
    let mut block = [0i16; 2304];
    let mut pcm = Vec::new();
    let bitrates = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    // SAFETY: State matches the bridge's size/alignment contract.
    unsafe { nano_mp3_reset(state.0.as_mut_ptr()) };
    while !file.is_empty() && !file.starts_with(b"TAG") {
        assert_eq!(file[0], 0xff);
        assert_eq!(file[1] & 0xfe, 0xfa);
        assert_ne!(file[3] >> 6, 3);
        let kbps = bitrates[usize::from(file[2] >> 4)];
        let bytes = 144_000 * kbps / sample_rate + u32::from((file[2] >> 1) & 1);
        let (frame, rest) = file.split_at(bytes as usize);
        // SAFETY: pass a complete frame and disjoint, sized state and PCM buffers.
        let count = unsafe {
            nano_mp3_decode(
                state.0.as_mut_ptr(),
                frame.as_ptr(),
                bytes,
                block.as_mut_ptr(),
                noop,
                std::ptr::null_mut(),
                u32::MAX,
            )
        };
        assert_eq!(count, 1152);
        pcm.extend(
            block
                .chunks_exact(2)
                .map(|frame| [i32::from(frame[0]) << 16, i32::from(frame[1]) << 16]),
        );
        file = rest;
    }
    pcm
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn tagged_duration_matches_native_and_converted_pcm() {
    // Prefix an MPEG-2 mono Info frame with a count and LAME delay/padding.
    let first = start(MONO) as usize;
    let tag_bytes = 72_000 * 48 / 22_050;
    let mut tagged_mono = MONO[..first].to_vec();
    let mut tag = vec![0; tag_bytes];
    tag[..4].copy_from_slice(&MONO[first..first + 4]);
    tag[13..29].copy_from_slice(b"Info\0\0\0\x01\0\0\0\x08LAME");
    // Delay 576 and padding 672 remove 1,248 samples from the declared 4,608.
    tag[46..49].copy_from_slice(&[0x24, 0x02, 0xa0]);
    tagged_mono.extend(tag);
    tagged_mono.extend_from_slice(&MONO[first..]);

    for (file, rate, expected) in [
        (PULSE, 44_100, 27_342),
        (CRC, 44_100, 132_300),
        (&tagged_mono, 22_050, 7_315),
    ] {
        let offset = start(file) as usize;
        let data = &file[offset..];
        let prefix = &data[..data.len().min(mp3::DURATION_PREFIX)];
        let policy = if rate == 44_100 {
            OutputPolicy::Native
        } else {
            OutputPolicy::Convert48k
        };
        let (status, pcm, _, tagged) = mailbox_decode(file, rate, policy, 77);
        assert_eq!(status, Status::End);
        assert!(tagged.is_some());
        assert_eq!(
            mp3::playback_duration(prefix, data.len() as u32),
            Some((rate, pcm.len() as u32))
        );
        assert_eq!(pcm.len(), expected);
    }
}

#[test]
fn native_vbr_and_crc_cbr_match_every_trimmed_pv_sample() {
    for (file, frames) in [(PULSE, 27_342), (CRC, 132_300)] {
        let offset = start(file) as usize;
        let rate = probe(file);
        assert_eq!(rate, 44_100);
        let tag_frame_len = 144_000 * if file == PULSE { 64 } else { 192 } / rate;
        let source = raw_pv_mpeg1_stereo(&file[offset + tag_frame_len as usize..], rate);
        let (status, pcm, decoded, expected) = mailbox_decode(file, rate, OutputPolicy::Native, 29);
        assert_eq!(status, Status::End);
        assert_eq!(decoded, frames as u64);
        assert_eq!(expected, Some(decoded));
        // The fixtures declare 576 encoder + 529 decoder delay samples.
        assert_eq!(pcm, source[1105..1105 + frames]);
    }
}

fn checksum(pcm: &[Stereo]) -> u32 {
    pcm.iter()
        .flatten()
        .flat_map(|&word| {
            assert_eq!(word & 0xffff, 0);
            ((word >> 16) as i16).to_le_bytes()
        })
        .fold(0x811c9dc5u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
        })
}

#[test]
fn conversion_matches_legacy_pcm_at_44k1_and_22k05() {
    for (file, frames, native, hash) in [
        (PULSE, 29_760, 27_342, 0xd25e0bf0),
        (CRC, 144_000, 132_300, 0x1b08925d),
        (MONO, 10_032, 4_608, 0x31dca4e5),
    ] {
        let rate = probe(file);
        let (status, pcm, decoded, expected) =
            mailbox_decode(file, rate, OutputPolicy::Convert48k, 31);
        assert_eq!(status, Status::End);
        if file == MONO {
            assert_eq!(rate, 22_050);
            assert!(pcm.iter().all(|frame| frame[0] == frame[1]));
            assert_eq!(expected, None);
        } else {
            assert_eq!(expected, Some(native));
        }
        assert_eq!(pcm.len(), frames);
        assert_eq!(decoded, native);
        assert_eq!(checksum(&pcm), hash);
    }
}

#[test]
fn rate_mismatch_truncation_and_probe_faults_are_distinct() {
    let (status, pcm, decoded, _) = mailbox_decode(PULSE, 48_000, OutputPolicy::Native, 61);
    assert_eq!((status, pcm.len(), decoded), (Status::DecodeFault, 0, 0));
    let (status, _, _, _) = mailbox_decode(
        &MONO[..MONO.len() - 5],
        22_050,
        OutputPolicy::Convert48k,
        61,
    );
    assert_eq!(status, Status::DecodeFault);

    let mut probe = HeaderProbe::new(u32::MAX, u32::MAX);
    assert_eq!(probe.poll(|_, _| unreachable!()), Err(Fault::Decode));
    let mut probe = HeaderProbe::new(0, 4);
    assert_eq!(probe.poll(|_, _| Err(Fault::Source)), Err(Fault::Source));
    assert_eq!(probe.poll(|_, _| Ok(5)), Err(Fault::Protocol));
    assert_eq!(
        probe.poll(|_, dst| {
            dst.copy_from_slice(&PULSE[start(PULSE) as usize..][..4]);
            Ok(4)
        }),
        Err(Fault::Decode)
    );

    // Change the rate bits on a subsequent audio header.
    let mut file = MONO.to_vec();
    let second = 72_000 * 48 / 22_050;
    assert_eq!(file[second], 0xff);
    file[second + 2] |= 4;
    let (status, _, _, _) = mailbox_decode(&file, 22_050, OutputPolicy::Convert48k, 53);
    assert_eq!(status, Status::DecodeFault);
}

#[test]
fn stop_with_pending_io_and_source_fault_terminate_the_worker() {
    for stop in [true, false] {
        let size = PULSE.len() as u32;
        let mut work = Box::new(Workspace::EMPTY);
        let mut decoder =
            CoreMp3::new(start(PULSE), size, 44_100, OutputPolicy::Native, &mut work).unwrap();
        let mut mailbox = Mailbox::new();
        let (mut client, mut worker) = mailbox.split(size);
        assert_eq!(worker.poll(&mut decoder), Status::Running);
        if stop {
            client.request_stop();
            assert_eq!(worker.poll(&mut decoder), Status::Stopped);
        } else {
            assert!(client.poll_input(|_, _| Err(Fault::Source)));
            assert_eq!(worker.poll(&mut decoder), Status::SourceFault);
        }
        assert!(!client.poll_pcm(|_| unreachable!()));
        assert_eq!(decoder.decoded_native_frames(), 0);
    }

    let mut work = Box::new(Workspace::EMPTY);
    let mut decoder = CoreMp3::new(
        start(PULSE),
        PULSE.len() as u32,
        44_100,
        OutputPolicy::Native,
        &mut work,
    )
    .unwrap();
    let mut pcm = [[0; 2]; PCM_FRAMES];
    assert_eq!(
        decoder.poll(|_, _| Ok(0), &mut pcm),
        Ok(DecodePoll::Pending)
    );
    assert_eq!(
        decoder.poll(|_, dst| Ok(dst.len() + 1), &mut pcm),
        Err(Fault::Protocol)
    );
}

#[test]
fn vbri_declared_frame_count_keeps_the_first_frame() {
    let mut file = PULSE.to_vec();
    let offset = start(&file) as usize;
    // The existing silent Xing header frame also has room for a VBRI header.
    file[offset + 36..offset + 40].copy_from_slice(b"VBRI");
    file[offset + 50..offset + 54].copy_from_slice(&3u32.to_be_bytes());
    let source = raw_pv_mpeg1_stereo(&file[offset..], 44_100);
    let (status, pcm, decoded, expected) = mailbox_decode(&file, 44_100, OutputPolicy::Native, 19);
    assert_eq!(status, Status::End);
    assert_eq!(decoded, 3 * 1152);
    assert_eq!(expected, Some(decoded));
    assert_eq!(pcm, source[..decoded as usize]);
    #[cfg(feature = "audio-engine-output-irq")]
    assert_eq!(
        mp3::playback_duration(
            &file[offset..offset + mp3::DURATION_PREFIX],
            (file.len() - offset) as u32,
        ),
        Some((44_100, 3 * 1152))
    );
}

#[test]
fn ffmpeg_generated_native_and_lower_rate_streams() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let Some(ffmpeg) = std::env::var_os("ECHOLAB_TEST_MP3_FFMPEG") else {
        return;
    };
    for rate in [
        8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000,
    ] {
        let channels = if rate == 48_000 { "2" } else { "1" };
        let generated = Command::new(&ffmpeg)
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!(
                "sine=frequency=783:sample_rate={rate}:duration=0.31"
            ))
            .args(["-ac", channels, "-c:a", "libmp3lame", "-b:a", "48k"])
            .args([
                "-id3v2_version",
                "0",
                "-write_xing",
                "0",
                "-f",
                "mp3",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(generated.status.success(), "{:?}", generated.stderr);
        let file = generated.stdout;
        assert_eq!(probe(&file), rate);
        let policy = if rate >= 44_100 {
            OutputPolicy::Native
        } else {
            OutputPolicy::Convert48k
        };
        let (status, pcm, decoded, expected) = mailbox_decode(&file, rate, policy, 77);
        assert_eq!(status, Status::End);
        assert_eq!(expected, None);
        #[cfg(feature = "audio-engine-output-irq")]
        assert_eq!(
            mp3::playback_duration(&file[..mp3::DURATION_PREFIX], file.len() as u32),
            Some((rate, pcm.len() as u32))
        );
        if channels == "1" {
            assert!(pcm.iter().all(|frame| frame[0] == frame[1]));
        }
        if policy == OutputPolicy::Convert48k {
            assert_eq!(
                pcm.len() as u64,
                (decoded * 48_000).div_ceil(u64::from(rate))
            );
            continue;
        }

        let mut reference = Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "mp3", "-i", "pipe:0"])
            .args(["-ac", channels, "-f", "s16le", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        reference.stdin.take().unwrap().write_all(&file).unwrap();
        let reference = reference.wait_with_output().unwrap();
        assert!(reference.status.success());
        let channels: usize = channels.parse().unwrap();
        assert_eq!(decoded as usize, pcm.len());
        assert_eq!(reference.stdout.len(), pcm.len() * channels * 2);
        let mut squared_error = 0u64;
        let mut max_error = 0;
        for (actual, expected) in pcm.iter().zip(reference.stdout.chunks_exact(2 * channels)) {
            for (sample, bytes) in actual.iter().zip(expected.chunks_exact(2)) {
                let expected = i32::from(i16::from_le_bytes([bytes[0], bytes[1]]));
                let error = ((sample >> 16) - expected).unsigned_abs();
                max_error = max_error.max(error);
                squared_error += u64::from(error).pow(2);
            }
        }
        let rms_error = (squared_error as f64 / (pcm.len() * channels) as f64).sqrt();
        println!("{rate} Hz: {rms_error:.3} PCM16 LSB RMS, {max_error} LSB max");
        assert!(max_error <= 3 && rms_error <= 1.5);
    }
}
