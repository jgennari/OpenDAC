use echolab_board::{
    fat::{BlockDevice, DirectoryStep, Error, Fat32, FileStep},
    wav::WavReader,
};
use std::{cell::Cell, time::Instant};

const FAT_SECTORS: u64 = 550;
const DATA: u64 = 1 + FAT_SECTORS;
const CLUSTERS: u64 = 70_000;
const FILE_CLUSTERS: u32 = 16_384;
const DIR_CLUSTERS: u32 = 256;
const EOC: u32 = 0x0fff_ffff;

fn dir(i: u32) -> u32 {
    2 + (i * 257) % 8192
}

fn file(i: u32) -> u32 {
    9000 + (i * 8191) % FILE_CLUSTERS
}

fn put32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

struct Disk<'a> {
    reads: &'a Cell<usize>,
    dirs: u32,
    file_cycle: bool,
    directory_cycle: bool,
}

impl BlockDevice for Disk<'_> {
    type Error = ();

    fn sectors(&self) -> u64 {
        DATA + CLUSTERS
    }

    fn read_sector(&mut self, lba: u64, buf: &mut [u8; 512]) -> Result<(), ()> {
        assert!(lba < self.sectors());
        self.reads.set(self.reads.get() + 1);
        buf.fill(0);
        if lba == 0 {
            buf[11..13].copy_from_slice(&512u16.to_le_bytes());
            buf[13] = 1;
            buf[14] = 1;
            buf[16] = 1;
            put32(buf, 32, self.sectors() as u32);
            put32(buf, 36, FAT_SECTORS as u32);
            put32(buf, 44, dir(0));
            buf[510..].copy_from_slice(&[0x55, 0xaa]);
        } else if lba < DATA {
            for i in 0..128 {
                let cluster = (lba as u32 - 1) * 128 + i;
                let link = match cluster {
                    2..=8193 => {
                        // 257 and 7937 are multiplicative inverses mod 8192.
                        let index = ((cluster - 2) * 7937) % 8192;
                        if self.directory_cycle && index == 4 {
                            dir(2)
                        } else if index + 1 >= self.dirs {
                            EOC
                        } else {
                            dir(index + 1)
                        }
                    }
                    9000..=25383 => {
                        // 8191 is its own inverse mod 16384.
                        let index = ((cluster - 9000) * 8191) % FILE_CLUSTERS;
                        if self.file_cycle && index == 4 {
                            file(2)
                        } else if index + 1 == FILE_CLUSTERS {
                            EOC
                        } else {
                            file(index + 1)
                        }
                    }
                    _ => 0,
                };
                put32(buf, i as usize * 4, link);
            }
        } else {
            let cluster = (lba - DATA + 2) as u32;
            if cluster < 9000 {
                let index = ((cluster - 2) * 7937) % 8192;
                assert!(index < self.dirs);
                for (i, slot) in buf.chunks_exact_mut(32).enumerate() {
                    let number = index * 16 + i as u32;
                    slot[..8].copy_from_slice(format!("T{number:07}").as_bytes());
                    slot[8..11].copy_from_slice(b"WAV");
                    slot[26..28].copy_from_slice(&(file(0) as u16).to_le_bytes());
                    put32(slot, 28, FILE_CLUSTERS * 512);
                }
            } else {
                let index = ((cluster - 9000) * 8191) % FILE_CLUSTERS;
                buf.fill(index as u8);
                if index == 0 {
                    let size = FILE_CLUSTERS * 512;
                    buf[..4].copy_from_slice(b"RIFF");
                    put32(buf, 4, size - 8);
                    buf[8..16].copy_from_slice(b"WAVEfmt ");
                    put32(buf, 16, 16);
                    put32(buf, 20, 0x0002_0001);
                    put32(buf, 24, 48_000);
                    put32(buf, 28, 192_000);
                    put32(buf, 32, 0x0010_0004);
                    buf[36..40].copy_from_slice(b"data");
                    put32(buf, 40, size - 44);
                    buf[44..48].copy_from_slice(&[42, 0, 0xd6, 0xff]);
                }
            }
        }
        Ok(())
    }
}

#[test]
fn fragmented_library_pages_and_startup() {
    for dirs in [1, DIR_CLUSTERS] {
        let reads = Cell::new(0);
        let mut disk = Disk {
            reads: &reads,
            dirs,
            file_cycle: false,
            directory_cycle: false,
        };
        let start = Instant::now();
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut directory = fs.root_cursor();
        let mut entries = 0;
        let mut first_reads = 0;
        let mut first_time = None;
        loop {
            let before = reads.get();
            let step = fs.poll_dir(&mut directory).unwrap();
            assert!(reads.get() - before <= 1);
            match step {
                DirectoryStep::Pending => {}
                DirectoryStep::Entry(entry) => {
                    assert_eq!(entry.name.to_string(), format!("T{entries:07}.WAV"));
                    entries += 1;
                    if entries == 1 {
                        first_reads = reads.get();
                        first_time = Some(start.elapsed());
                    }
                    if entries == 16 {
                        assert_eq!(reads.get(), 2);
                    }
                }
                DirectoryStep::End => break,
            }
        }
        assert_eq!(entries, dirs * 16);
        assert!(reads.get() <= 1 + 3 * dirs as usize);
        println!(
            "entries={entries} first={:?}/{first_reads} reads scan={:?}/{} reads",
            first_time.unwrap(),
            start.elapsed(),
            reads.get()
        );

        let mut disk = Disk {
            reads: &reads,
            dirs,
            file_cycle: false,
            directory_cycle: false,
        };
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut directory = fs.root_cursor();
        let DirectoryStep::Entry(entry) = fs.poll_dir(&mut directory).unwrap() else {
            panic!("first entry unavailable");
        };
        let before = reads.get();
        let start = Instant::now();
        let mut cursor = fs.file_cursor(entry).unwrap();
        let mut wav = WavReader::open(fs.bind_file(&mut cursor)).unwrap();
        let mut frames = [[0; 2]];
        assert_eq!(wav.read_frames(&mut frames), Ok(1));
        assert_eq!(frames, [[42, -42]]);
        let lazy_reads = reads.get() - before;
        assert_eq!(lazy_reads, 2);
        let lazy_elapsed = start.elapsed();

        // Start again with an independent, cold cache.
        let mut disk = Disk {
            reads: &reads,
            dirs,
            file_cycle: false,
            directory_cycle: false,
        };
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let before = reads.get();
        let start = Instant::now();
        let file = fs.open("T0000000.WAV").unwrap();
        let mut wav = WavReader::open(file).unwrap();
        assert_eq!(wav.read_frames(&mut frames), Ok(1));
        assert_eq!(frames, [[42, -42]]);
        let eager_reads = reads.get() - before;
        println!(
            "first PCM lazy={lazy_elapsed:?}/{lazy_reads} reads eager={:?}/{eager_reads} reads",
            start.elapsed()
        );
        assert!(eager_reads >= FILE_CLUSTERS as usize);
    }
    println!(
        "Entry={} DirectoryCursor={} FileCursor={}",
        size_of::<echolab_board::fat::Entry>(),
        size_of::<echolab_board::fat::DirectoryCursor>(),
        size_of::<echolab_board::fat::FileCursor>()
    );
}

#[test]
fn sequential_fragmented_file_sector_cost_and_backward_seek() {
    let reads = Cell::new(0);
    let mut disk = Disk {
        reads: &reads,
        dirs: DIR_CLUSTERS,
        file_cycle: false,
        directory_cycle: false,
    };
    let mut fs = Fat32::mount(&mut disk).unwrap();
    let mut directory = fs.root_cursor();
    let DirectoryStep::Entry(entry) = fs.poll_dir(&mut directory).unwrap() else {
        panic!("first directory entry unavailable");
    };
    let mut cursor = fs.file_cursor(entry).unwrap();
    let start = Instant::now();
    let before = reads.get();
    let mut dst = [255; 1];
    for index in 0..FILE_CLUSTERS {
        let offset = u64::from(index) * 512 + 511;
        loop {
            let before = reads.get();
            let result = fs.poll_file(&mut cursor, offset, &mut dst).unwrap();
            assert!(reads.get() - before <= 1);
            if result == FileStep::Read(1) {
                break;
            }
            assert_eq!(result, FileStep::Pending);
        }
        assert_eq!(dst, [index as u8]);
    }
    println!(
        "sequential fragmented access={:?}/{} reads",
        start.elapsed(),
        reads.get() - before
    );
    assert_eq!(
        fs.poll_file(&mut cursor, 511, &mut dst),
        Ok(FileStep::Read(1))
    );
    assert_eq!(dst, [0]);
    assert_eq!(
        fs.poll_file(&mut cursor, u64::from(FILE_CLUSTERS) * 512, &mut dst),
        Ok(FileStep::Read(0))
    );
}

#[test]
fn file_polls_interleave_and_stop_before_repeating_a_cluster() {
    let reads = Cell::new(0);
    let mut disk = Disk {
        reads: &reads,
        dirs: DIR_CLUSTERS,
        file_cycle: true,
        directory_cycle: false,
    };
    let mut fs = Fat32::mount(&mut disk).unwrap();
    let mut directory = fs.root_cursor();
    let DirectoryStep::Entry(entry) = fs.poll_dir(&mut directory).unwrap() else {
        panic!("first directory entry unavailable");
    };
    let mut cursor = fs.file_cursor(entry).unwrap();
    let mut bytes = [255; 10];
    let mut offsets = 0;
    loop {
        let before = reads.get();
        let result = fs.poll_file(&mut cursor, offsets * 512 + 511, &mut bytes);
        assert!(reads.get() - before <= 1);
        match result {
            Ok(FileStep::Pending) => {
                assert!(matches!(
                    fs.poll_dir(&mut directory),
                    Ok(DirectoryStep::Entry(_))
                ));
            }
            Ok(FileStep::Read(1)) => {
                assert!(offsets < 5);
                assert_eq!(bytes[0], offsets as u8);
                assert_eq!(bytes[1..], [255; 9]);
                offsets += 1;
            }
            Err(Error::Cycle) => {
                assert!(offsets >= 2);
                break;
            }
            other => panic!("unexpected result {other:?}"),
        }
    }
}

#[test]
fn detached_directory_never_publishes_repeated_clusters_from_a_tail_cycle() {
    let reads = Cell::new(0);
    let mut disk = Disk {
        reads: &reads,
        dirs: 5,
        file_cycle: false,
        directory_cycle: true,
    };
    let mut fs = Fat32::mount(&mut disk).unwrap();
    let mut cursor = fs.root_cursor();
    let mut entries = 0;
    loop {
        let before = reads.get();
        let step = fs.poll_dir(&mut cursor);
        assert!(reads.get() - before <= 1);
        match step {
            Ok(DirectoryStep::Entry(entry)) => {
                assert!(entries < 5 * 16);
                assert_eq!(entry.name.to_string(), format!("T{entries:07}.WAV"));
                entries += 1;
            }
            Ok(DirectoryStep::Pending) => {}
            Err(Error::Cycle) => break,
            other => panic!("unexpected directory step {other:?}"),
        }
    }
    assert!(entries >= 16);
    assert_eq!(fs.poll_dir(&mut cursor), Err(Error::Cycle));
}
