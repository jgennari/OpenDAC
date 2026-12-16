//! Host-only integration across a sector boundary and a partial final refill.
use echolab_board::audio::{BUFFER_FRAMES, MockConsumer};
use echolab_board::wav::{ReadAt, WavReader};

struct File(Vec<u8>);

impl ReadAt for File {
    type Error = ();

    fn byte_len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, ()> {
        let at = usize::try_from(offset).map_err(|_| ())?;
        let src = self.0.get(at..).ok_or(())?;
        let n = src.len().min(dst.len()).min(512 - at % 512).min(13);
        dst[..n].copy_from_slice(&src[..n]);
        Ok(n)
    }
}

#[test]
fn fragmented_wav_to_mock_slots() {
    let size = 4 * (BUFFER_FRAMES as u32 + 1);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    for i in 0..=BUFFER_FRAMES as i16 {
        bytes.extend(i.to_le_bytes());
        bytes.extend((-i).to_le_bytes());
    }
    let mut file = File(bytes);
    let mut reader = WavReader::open(&mut file).unwrap();
    let mut sink = MockConsumer::default();
    for _ in 0..2 {
        assert!(sink.refill(|pcm| reader.read_frames(pcm).unwrap()));
    }
    assert_eq!(reader.remaining_frames(), 0);
    let mut out = [[0; 2]; BUFFER_FRAMES];
    assert!(sink.consume(&mut out));
    assert_eq!(out[1], [0x00010000, 0xffff0000]);
    assert!(sink.consume(&mut out));
    assert_eq!(out[0], [0x01e00000, 0xfe200000]);
    assert!(out[1..].iter().all(|v| *v == [0, 0]));
    assert!(!sink.consume(&mut out));
    assert_eq!(out, [[0; 2]; BUFFER_FRAMES]);
}
