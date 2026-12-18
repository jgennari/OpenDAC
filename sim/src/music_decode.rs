//! Bounded WAV, FLAC, and MP3 preparation shared by the native outputs.
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    fs::OpenOptions,
    io::{Cursor, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use symphonia::core::{
    codecs::audio::{AudioDecoderOptions, well_known::CODEC_ID_MP3},
    common::Limit,
    formats::{TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_PCM_BYTES: usize = 128 * 1024 * 1024;
pub(crate) const HEADER_BYTES: usize = 44;

#[cfg(test)]
fn load(path: &Path) -> Result<Vec<u8>, String> {
    read_and_decode(path, &AtomicBool::new(false))
}

pub(super) fn read_and_decode(path: &Path, cancelled: &AtomicBool) -> Result<Vec<u8>, String> {
    if cancelled.load(Relaxed) {
        return Err("Music preparation cancelled".into());
    }
    let info = path
        .metadata()
        .map_err(|err| format!("Cannot inspect music file: {err}"))?;
    if !info.is_file() {
        return Err("Music must be a nonempty regular file".into());
    }
    // Recheck the opened file in case the path changed. On Unix, use a
    // nonblocking open so a replacement FIFO cannot stall playback.
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    let mut file = options
        .open(path)
        .map_err(|err| format!("Cannot open music file: {err}"))?;
    let info = file
        .metadata()
        .map_err(|err| format!("Cannot inspect music file: {err}"))?;
    if !info.is_file() || info.len() == 0 {
        return Err("Music must be a nonempty regular file".into());
    }
    if info.len() > MAX_FILE_BYTES {
        return Err("Music file exceeds 64 MiB".into());
    }

    // Snapshot at most the validated length, including if the source grows.
    let mut source = Vec::new();
    source
        .try_reserve_exact(info.len() as usize)
        .map_err(|err| format!("Cannot allocate music input: {err}"))?;
    source.resize(info.len() as usize, 0);
    for chunk in source.chunks_mut(64 * 1024) {
        if cancelled.load(Relaxed) {
            return Err("Music preparation cancelled".into());
        }
        file.read_exact(chunk)
            .map_err(|err| format!("Cannot read music file: {err}"))?;
    }
    if file
        .read(&mut [0])
        .map_err(|err| format!("Cannot read music file: {err}"))?
        != 0
    {
        return Err("Music file grew while it was being read".into());
    }
    decode_inner(source, MAX_PCM_BYTES, cancelled)
}

#[cfg(test)]
pub(super) fn decode(source: Vec<u8>, pcm_limit: usize) -> Result<Vec<u8>, String> {
    decode_inner(source, pcm_limit, &AtomicBool::new(false))
}

fn decode_inner(
    source: Vec<u8>,
    pcm_limit: usize,
    cancelled: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if let [b'R', b'I', b'F', b'F', a, b, c, d, ..] = source.as_slice() {
        let riff_bytes = u32::from_le_bytes([*a, *b, *c, *d]);
        if riff_bytes != u32::MAX && u64::from(riff_bytes) + 8 > source.len() as u64 {
            return Err("WAV file is truncated".into());
        }
    }
    let stream = MediaSourceStream::new(Box::new(Cursor::new(source)), Default::default());
    let metadata = MetadataOptions::default()
        .limit_tag_bytes(Limit::Maximum(0))
        .limit_visual_bytes(Limit::Maximum(0));
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), stream, Default::default(), metadata)
        .map_err(|err| format!("Cannot read WAV, FLAC, or MP3: {err}"))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("Music file has no audio track")?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or("Music file has no supported audio codec")?;
    let rate = params.sample_rate.ok_or("Music file has no sample rate")?;
    let channels = params
        .channels
        .as_ref()
        .ok_or("Music file has no channel information")?
        .count();
    if !(8_000..=192_000).contains(&rate) || !(1..=2).contains(&channels) {
        return Err("Music requires mono or stereo audio at 8–192 kHz".into());
    }
    let bytes_per_frame = channels * size_of::<i16>();
    let expected_frames = track.num_frames.filter(|&frames| frames > 0);
    // An untagged MP3 can have an estimated frame count based on bitrate.
    let require_exact_frames = params.codec != CODEC_ID_MP3;
    if require_exact_frames
        && expected_frames.is_some_and(|frames| frames > (pcm_limit / bytes_per_frame) as u64)
    {
        return Err("Decoded music exceeds 128 MiB".into());
    }
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|err| format!("Cannot initialize music decoder: {err}"))?;

    let mut wav = vec![0; HEADER_BYTES];
    while let Some(packet) = format
        .next_packet()
        .map_err(|err| format!("Cannot read music packet: {err}"))?
    {
        if cancelled.load(Relaxed) {
            return Err("Music preparation cancelled".into());
        }
        if packet.track_id != track_id {
            continue;
        }
        let samples = decoder
            .decode(&packet)
            .map_err(|err| format!("Cannot decode music: {err}"))?;
        if samples.spec().rate() != rate || samples.num_planes() != channels {
            return Err("The music sample rate or channel count changed mid-track".into());
        }
        let start = wav.len();
        let remaining_frames = (pcm_limit - (start - HEADER_BYTES)) / bytes_per_frame;
        if samples.frames() > remaining_frames {
            return Err("Decoded music exceeds 128 MiB".into());
        }
        let end = start + samples.frames() * bytes_per_frame;
        if end > wav.capacity() {
            let capacity = (wav.capacity().saturating_mul(2))
                .max(end)
                .min(HEADER_BYTES + pcm_limit);
            wav.try_reserve_exact(capacity - start)
                .map_err(|err| format!("Cannot allocate decoded music: {err}"))?;
        }
        wav.resize(end, 0);
        samples.copy_bytes_interleaved_as::<i16, _>(&mut wav[start..end]);
        #[cfg(target_endian = "big")]
        for sample in wav[start..end].chunks_exact_mut(2) {
            sample.swap(0, 1);
        }
    }

    let pcm_bytes = wav.len() - HEADER_BYTES;
    if pcm_bytes == 0 {
        return Err("Music file contains no playable samples".into());
    }
    if require_exact_frames
        && expected_frames.is_some_and(|n| n != (pcm_bytes / bytes_per_frame) as u64)
    {
        return Err(
            "Music file ended with a different sample count than its header declares".into(),
        );
    }

    wav[0..4].copy_from_slice(b"RIFF");
    wav[4..8].copy_from_slice(&(36 + pcm_bytes as u32).to_le_bytes());
    wav[8..16].copy_from_slice(b"WAVEfmt ");
    wav[16..20].copy_from_slice(&16_u32.to_le_bytes());
    wav[20..22].copy_from_slice(&1_u16.to_le_bytes());
    wav[22..24].copy_from_slice(&(channels as u16).to_le_bytes());
    wav[24..28].copy_from_slice(&rate.to_le_bytes());
    wav[28..32].copy_from_slice(&(rate * bytes_per_frame as u32).to_le_bytes());
    wav[32..34].copy_from_slice(&(bytes_per_frame as u16).to_le_bytes());
    wav[34..36].copy_from_slice(&16_u16.to_le_bytes());
    wav[36..40].copy_from_slice(b"data");
    wav[40..44].copy_from_slice(&(pcm_bytes as u32).to_le_bytes());
    Ok(wav)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::Write;

    pub(in crate::music_audio) fn stereo_wav() -> Vec<u8> {
        let mut wav = b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        wav.extend(48_000_u32.to_le_bytes());
        wav.extend(192_000_u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data\x08\0\0\0");
        for sample in [-32768_i16, 32767, 1234, -1234] {
            wav.extend(sample.to_le_bytes());
        }
        wav
    }

    fn silent_mp3() -> Vec<u8> {
        // MPEG-1 Layer III, 128 kb/s, 44.1 kHz stereo. Zero-filled side
        // information and main data encode silence.
        let mut frame = [0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        frame.repeat(4)
    }

    #[test]
    fn wav_decodes_interleaved_samples_without_opening_playback() {
        let input = stereo_wav();
        assert_eq!(decode(input.clone(), 8).unwrap(), input);
        assert!(decode(input, 7).unwrap_err().contains("exceeds"));
    }

    #[test]
    fn flac_decodes_to_pcm_without_opening_playback() {
        // FFmpeg-generated 44.1 kHz mono FLAC. Its sole frame encodes
        // 192 copies of sample 1234. STREAMINFO is the only metadata.
        let fixture = [
            0x66, 0x4c, 0x61, 0x43, 0x80, 0, 0, 0x22, 0, 0xc0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x0a,
            0xc4, 0x40, 0xf0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff,
            0xf8, 0x19, 0x08, 0, 0xba, 0x01, 0x82, 0x69, 0xbd, 0xd9,
        ];
        let wav = decode(fixture.to_vec(), MAX_PCM_BYTES).unwrap();
        assert_eq!(&wav[22..24], &1_u16.to_le_bytes());
        assert_eq!(&wav[24..28], &44_100_u32.to_le_bytes());
        assert_eq!(&wav[44..], 1234_i16.to_le_bytes().repeat(192));
    }

    #[test]
    fn mp3_decodes_to_pcm_and_checks_the_actual_sample_count() {
        let pcm_bytes = 4 * 1152 * 2 * 2;
        let wav = decode(silent_mp3(), pcm_bytes).unwrap();
        assert_eq!(&wav[22..24], &2_u16.to_le_bytes());
        assert_eq!(&wav[24..28], &44_100_u32.to_le_bytes());
        assert_eq!(&wav[44..], vec![0; pcm_bytes]);
        assert!(
            decode(silent_mp3(), pcm_bytes - 1)
                .unwrap_err()
                .contains("exceeds")
        );
    }

    #[test]
    fn rejects_truncated_unsupported_and_empty_audio() {
        let mut truncated = stereo_wav();
        truncated.pop();
        assert!(
            decode(truncated, MAX_PCM_BYTES)
                .unwrap_err()
                .contains("truncated")
        );
        assert!(decode(b"not an audio file".to_vec(), MAX_PCM_BYTES).is_err());
        let mut empty = stereo_wav();
        empty.truncate(HEADER_BYTES);
        empty[4..8].copy_from_slice(&36_u32.to_le_bytes());
        empty[40..44].fill(0);
        assert!(decode(empty, MAX_PCM_BYTES).is_err());
    }

    #[test]
    fn loads_regular_file_and_rejects_an_oversized_file() {
        let path =
            std::env::temp_dir().join(format!("echolab-music-test-{}.wav", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let results = (|| {
            let input = stereo_wav();
            file.write_all(&input)?;
            let decoded = load(&path);
            file.set_len(MAX_FILE_BYTES + 1)?;
            Ok::<_, std::io::Error>((input, decoded, load(&path)))
        })();
        std::fs::remove_file(path).unwrap();
        let (input, decoded, oversized) = results.unwrap();
        assert_eq!(decoded.unwrap(), input);
        assert!(oversized.unwrap_err().contains("exceeds 64 MiB"));
    }
}
