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
fn sector(lba: u32, b: &mut [u8; 512]) {
    b.fill(0);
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
}

struct Socket<'a> {
    command: Option<Command>,
    fifo: &'a mut [u8; 512],
    offset: Option<usize>,
    remove_at_fragment: bool,
    removed: bool,
    aborted: bool,
}

impl Host for Socket<'_> {
    fn present(&mut self) -> bool {
        !self.removed
    }
    fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
        Ok(Poll::Ready(()))
    }
    fn start(&mut self, cmd: Command) -> Result<(), Error> {
        assert!(self.command.replace(cmd).is_none());
        assert!(self.offset.is_none());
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
                sector(lba, self.fifo);
                self.offset = Some(0);
                Short(0x900)
            }
            other => panic!("unexpected command {other:?}"),
        }))
    }
    fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
        let offset = self.offset.as_mut().unwrap();
        let data = &self.fifo;
        if *offset == data.len() {
            self.offset = None;
            return Ok(Poll::Ready(Data::Complete));
        }
        let word = u32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap());
        *offset += 4;
        Ok(Poll::Ready(Data::Word(word)))
    }
    fn abort(&mut self) {
        self.aborted = true;
        self.offset = None;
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

#[inline(never)]
fn check_display(ui: &Ui, title: &str) {
    let mut screen = Framebuffer::default();
    ui.render_with_title(&mut screen, title);
    assert!((0..128).any(|x| (0..32).any(|y| screen.pixel(x, y))));
}

struct Workspace {
    buffers: Buffers,
    library: Library,
    fifo: [u8; 512],
}

impl Workspace {
    const EMPTY: Self = Self {
        buffers: Buffers::EMPTY,
        library: Library::EMPTY,
        fifo: [0; 512],
    };
}

fn playback(workspace: &mut Workspace, remove: bool) -> u32 {
    let Workspace {
        buffers,
        library,
        fifo,
    } = workspace;
    let mut socket = Socket {
        command: None,
        fifo,
        offset: None,
        remove_at_fragment: remove,
        removed: false,
        aborted: false,
    };
    let mut card = Card::init(
        &mut socket,
        Limits {
            polls: 4,
            attempts: 2,
        },
    )
    .unwrap();
    let mut volume = Fat32::mount(&mut card).unwrap();
    let mut ui = Ui::default();
    library.open_root(&mut volume, &mut ui).unwrap();
    assert_eq!(library.title(&ui), "PHASE.WAV");
    check_display(&ui, library.title(&ui));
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
            assert!(output.refill(|pcm| {
                pcm.fill([123; 2]);
                assert_eq!(stream.read_frames(&mut ui, pcm).unwrap(), 0);
                assert!(pcm.iter().all(|&pair| pair == [0; 2]));
                0
            }));
            assert_eq!(output.service().unwrap(), Progress::Submitted);
            ui.input(Event::Play);
            assert!(stream.handle(&mut ui));
            assert_eq!(ui.transport(), Some(Transport::Playing));
        }
        if remove && block == 2 {
            let result = output.try_refill(|pcm| {
                pcm.fill([123; 2]);
                let read = stream.read_frames(&mut ui, pcm);
                assert!(pcm.iter().all(|&pair| pair == [0; 2]));
                read
            });
            assert!(result.is_err());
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
    assert_eq!(socket.aborted, remove);
    assert_eq!(socket.removed, remove);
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
static mut WORKSPACE: Workspace = Workspace::EMPTY;

fn marker() -> u32 {
    #[cfg(not(target_os = "none"))]
    let mut storage = Workspace::EMPTY;
    #[cfg(not(target_os = "none"))]
    let workspace = &mut storage;
    // SAFETY: the emulator enters Reset exactly once, with no concurrency.
    // Workspace fields contain only integer types, valid for every bit pattern.
    // Their initial values are never consumed, even with a dirty RAM image.
    #[cfg(target_os = "none")]
    let workspace = {
        let ptr = &raw mut WORKSPACE;
        unsafe { &mut *ptr }
    };
    let good = playback(workspace, false);
    let failed = playback(workspace, true);
    assert_ne!(good, failed);
    good ^ failed.rotate_left(7)
}

#[test]
fn menu_to_fragmented_wav_through_sd_and_fat() {
    let mut workspace = Workspace::EMPTY;
    playback(&mut workspace, false);
}

#[test]
fn removal_during_refill_discards_partial_audio() {
    let mut workspace = Workspace::EMPTY;
    playback(&mut workspace, true);
}
