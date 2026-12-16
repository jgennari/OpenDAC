#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(target_os = "none")]
mod proof;

#[cfg(not(target_os = "none"))]
fn main() {
    println!("{:#010x}", marker());
}

// Sparse SD card and mock DMA. The same fixture runs natively and in Unicorn.
use core::task::Poll;
use echolab::ui::{Event, Framebuffer, Transport, Ui};
use echolab_board::{
    audio::{BUFFER_FRAMES, SlotBuffer},
    fat::Fat32,
    i2s::{Buffers, MockDma, Progress, State, Tx},
    library::Library,
    sd::{Card, Command, Data, Error, Host, Limits, Response},
};

const PARTITION: u32 = 2048;
const FAT: u32 = PARTITION + 32;
const ROOT: u32 = FAT + 8192;
const FILE: u32 = ROOT + 8;
const FRAGMENT: u32 = ROOT + 8 * (105 - 2);
const FRAMES: usize = 1401;

// A 4 GiB card, one MBR partition and two non-contiguous 4 KiB clusters.
// Every unanticipated read fails, including a linear read past the first cluster.
fn sector(lba: u32) -> [u8; 512] {
    let mut b = [0; 512];
    let size = (FRAMES * 4 + 44) as u32;
    let total = (1u32 << 23) - PARTITION;
    match lba {
        0 => {
            b[450] = 0x0c;
            b[454..458].copy_from_slice(&PARTITION.to_le_bytes());
            b[458..462].copy_from_slice(&total.to_le_bytes());
            b[510..].copy_from_slice(&[0x55, 0xaa]);
        }
        PARTITION => {
            b[11..13].copy_from_slice(&512u16.to_le_bytes());
            b[13] = 8;
            b[14] = 32;
            b[16] = 1;
            b[32..36].copy_from_slice(&total.to_le_bytes());
            b[36..40].copy_from_slice(&8192u32.to_le_bytes());
            b[44] = 2;
            b[510..].copy_from_slice(&[0x55, 0xaa]);
        }
        FAT => {
            b[..12].fill(0xff);
            b[12] = 105;
            b[420..424].fill(0xff);
        }
        ROOT => {
            b[..11].copy_from_slice(b"PHASE   WAV");
            b[11] = 0x20;
            b[26] = 3;
            b[28..32].copy_from_slice(&size.to_le_bytes());
        }
        _ => {
            let index = if (FILE..FILE + 8).contains(&lba) {
                lba - FILE
            } else {
                assert!(
                    (FRAGMENT..FRAGMENT + 4).contains(&lba),
                    "unexpected sector {lba}"
                );
                lba - FRAGMENT + 8
            };
            if index == 0 {
                b[..4].copy_from_slice(b"RIFF");
                b[4..8].copy_from_slice(&(size - 8).to_le_bytes());
                b[8..40].copy_from_slice(
                    b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data",
                );
                b[40..44].copy_from_slice(&(size - 44).to_le_bytes());
            }
            for (i, pair) in b.chunks_exact_mut(4).enumerate() {
                let offset = index as usize * 128 + i;
                if (11..11 + FRAMES).contains(&offset) {
                    let v = (offset - 10) as i16;
                    pair[..2].copy_from_slice(&v.to_le_bytes());
                    pair[2..].copy_from_slice(&(-v).to_le_bytes());
                }
            }
        }
    }
    b
}

#[derive(Default)]
struct Socket {
    command: Option<Command>,
    fifo: Option<([u8; 512], usize)>,
    remove_at_fragment: bool,
    removed: bool,
    aborted: bool,
}

impl Host for Socket {
    fn present(&mut self) -> bool {
        !self.removed
    }
    fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
        Ok(Poll::Ready(()))
    }
    fn start(&mut self, cmd: Command) -> Result<(), Error> {
        assert!(self.command.replace(cmd).is_none());
        assert!(self.fifo.is_none());
        Ok(())
    }
    fn poll_response(&mut self) -> Result<Poll<Response>, Error> {
        use Command::*;
        use Response::*;
        Ok(Poll::Ready(match self.command.take().unwrap() {
            Idle => NoResponse,
            InterfaceCondition => Short(0x1aa),
            App => Short(0x20),
            OperatingCondition => Short(0xc0ff8000),
            AllSendCid => Long([42; 4]),
            SendRca => Short(1 << 16),
            SendCsd(1) => Long([0, 8191 << 16, 9 << 16, 1 << 30]),
            Select(1) | Status(1) => Short(0x900),
            Read(lba) => {
                self.removed = self.remove_at_fragment && lba == FRAGMENT;
                self.fifo = Some((sector(lba), 0));
                Short(0x900)
            }
            other => panic!("unexpected command {other:?}"),
        }))
    }
    fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
        let (data, offset) = self.fifo.as_mut().unwrap();
        if *offset == data.len() {
            self.fifo = None;
            return Ok(Poll::Ready(Data::Complete));
        }
        let word = u32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap());
        *offset += 4;
        Ok(Poll::Ready(Data::Word(word)))
    }
    fn abort(&mut self) {
        self.aborted = true;
        self.fifo = None;
    }
}

// Inspect the words that reach the final DMA boundary, including padding.
#[derive(Default)]
struct Wire {
    submitted: usize,
    digest: u32,
    remove: bool,
    in_flight: bool,
    halted: bool,
}

impl MockDma for &mut Wire {
    type Error = core::convert::Infallible;

    fn submit(&mut self, slots: &SlotBuffer, words: usize) -> Result<(), Self::Error> {
        assert!(!self.in_flight && !self.halted);
        assert_eq!(words, 960);
        self.in_flight = true;
        // The second interval is paused. A failed final refill must be silent.
        let block = self.submitted;
        for (i, &pair) in slots.iter().enumerate() {
            let frame = block.saturating_sub(1) * BUFFER_FRAMES + i;
            let silent = block == 1 || (self.remove && block == 3) || frame >= FRAMES;
            let v = if silent { 0 } else { (frame as u32 + 1) << 16 };
            assert_eq!(pair, [v, v.wrapping_neg()], "frame {frame}");
            for word in pair {
                self.digest = (self.digest ^ word.rotate_left(11)).wrapping_mul(0x01000193);
            }
        }
        self.submitted += 1;
        Ok(())
    }

    fn complete(&mut self) -> Result<bool, Self::Error> {
        assert!(self.in_flight);
        self.in_flight = false;
        Ok(true)
    }

    fn halt(&mut self) {
        assert!(!self.in_flight);
        self.halted = true;
    }
}

fn playback(socket: &mut Socket, buffers: &mut Buffers) -> u32 {
    let remove = socket.remove_at_fragment;
    let mut card = Card::init(
        socket,
        Limits {
            polls: 4,
            attempts: 2,
        },
    )
    .unwrap();
    let mut volume = Fat32::mount(&mut card).unwrap();
    let mut ui = Ui::default();
    let mut library = Library::open(&mut volume, &mut ui).unwrap();
    let mut screen = Framebuffer::default();
    assert_eq!(library.title(&ui), "PHASE.WAV");
    ui.render_with_title(&mut screen, library.title(&ui));
    assert_ne!(screen, Framebuffer::default());
    ui.input(Event::Play);
    let mut stream = library.handle(&mut volume, &mut ui).unwrap().unwrap();
    let mut wire = Wire {
        remove,
        digest: 0x811c9dc5,
        ..Wire::default()
    };
    let mut output = Tx::new(&mut wire, buffers);
    assert!(output.start());
    for block in 0..3 {
        if block == 1 {
            ui.input(Event::Play);
            assert!(stream.handle(&mut ui));
            assert_eq!(ui.transport(), Some(Transport::Paused));
            let mut silence = [[123; 2]; BUFFER_FRAMES];
            assert_eq!(stream.read_frames(&mut ui, &mut silence).unwrap(), 0);
            assert_eq!(silence, [[0; 2]; BUFFER_FRAMES]);
            assert!(output.refill(|pcm| stream.read_frames(&mut ui, pcm).unwrap()));
            assert_eq!(output.service().unwrap(), Progress::Submitted);
            ui.input(Event::Play);
            assert!(stream.handle(&mut ui));
            assert_eq!(ui.transport(), Some(Transport::Playing));
        }
        if remove && block == 2 {
            let mut partial = [[123; 2]; BUFFER_FRAMES];
            assert!(stream.read_frames(&mut ui, &mut partial).is_err());
            assert_eq!(partial, [[0; 2]; BUFFER_FRAMES]);
            assert_eq!(ui.transport(), Some(Transport::Failed));
            assert_eq!(output.service().unwrap(), Progress::Underflow);
            break;
        }
        assert!(output.refill(|pcm| stream.read_frames(&mut ui, pcm).unwrap()));
        assert_eq!(output.service().unwrap(), Progress::Submitted);
    }
    output.stop();
    assert_eq!(output.service().unwrap(), Progress::Idle);
    assert_eq!(output.state(), State::Stopped);
    assert!(wire.halted);
    assert_eq!(wire.submitted, 4);
    assert_eq!(
        ui.transport(),
        Some(if remove {
            Transport::Failed
        } else {
            Transport::Finished
        })
    );
    wire.digest
}

#[cfg(target_os = "none")]
#[unsafe(link_section = ".scratch")]
static mut AUDIO: Buffers = Buffers::EMPTY;

fn marker() -> u32 {
    #[cfg(not(target_os = "none"))]
    let mut storage = Buffers::EMPTY;
    #[cfg(not(target_os = "none"))]
    let buffers = &mut storage;
    // SAFETY: the emulator enters Reset exactly once, with no concurrency.
    // Both buffers contain only integer arrays, valid for every bit pattern.
    // Their initial values are never consumed, even with a dirty RAM image.
    #[cfg(target_os = "none")]
    let buffers = unsafe { &mut *(&raw mut AUDIO) };
    let mut normal = Socket::default();
    let mut removal = Socket {
        remove_at_fragment: true,
        ..Socket::default()
    };
    let good = playback(&mut normal, buffers);
    let failed = playback(&mut removal, buffers);
    assert!(!normal.aborted && removal.removed && removal.aborted);
    assert_ne!(good, failed);
    good ^ failed.rotate_left(7)
}

#[test]
fn menu_to_fragmented_wav_through_sd_and_fat() {
    let mut socket = Socket::default();
    let mut buffers = Buffers::EMPTY;
    playback(&mut socket, &mut buffers);
    assert!(!socket.aborted);
}

#[test]
fn removal_during_refill_discards_partial_audio() {
    let mut socket = Socket {
        remove_at_fragment: true,
        ..Socket::default()
    };
    let mut buffers = Buffers::EMPTY;
    playback(&mut socket, &mut buffers);
    assert!(socket.removed && socket.aborted);
}
