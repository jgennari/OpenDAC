use super::{EmmcImage, Event, Nano, control_input, expect_track, owner};
use opendac_xtask::metrics::{MIN_STACK_FREE_BYTES, MSP_BYTES, PSP_BYTES};

const RATE: u32 = 48_000;
const TITLE: &str = "INTERNAL.WAV";
const SECTOR_BYTES: usize = 512;

fn sample(frame: usize) -> i16 {
    4096 + (frame % 256) as i16 * 16
}

fn internal_track() -> EmmcImage {
    let frames = RATE * 12;
    let data_bytes = frames * 4;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend(4_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_bytes.to_le_bytes());
    for frame in 0..frames as usize {
        let left = sample(frame);
        wav.extend(left.to_le_bytes());
        wav.extend((-left / 2).to_le_bytes());
    }

    // Place an 8.3 file in the formatted eMMC root. The boot sector
    // describes two FATs and one sector per cluster, with root at cluster 2.
    const USER_START: u32 = 471_104;
    let mut card = EmmcImage::formatted();
    let boot = card.read_sector(USER_START).unwrap();
    assert_eq!(
        (boot[13], boot[16], &boot[44..48]),
        (1, 2, &[2, 0, 0, 0][..])
    );
    let fat = USER_START + u32::from(u16::from_le_bytes(boot[14..16].try_into().unwrap()));
    let fat_sectors = u32::from_le_bytes(boot[36..40].try_into().unwrap());
    let root = fat + 2 * fat_sectors;
    let mut dir = [0; SECTOR_BYTES];
    dir[..11].copy_from_slice(b"INTERNALWAV");
    dir[11] = 0x20;
    dir[26..28].copy_from_slice(&3_u16.to_le_bytes());
    dir[28..32].copy_from_slice(&(wav.len() as u32).to_le_bytes());
    card.store(root, dir);

    let clusters = wav.chunks(SECTOR_BYTES);
    let last = 2 + clusters.len() as u32;
    let mut entries = card.read_sector(fat).unwrap();
    for (cluster, bytes) in (3..=last).zip(clusters) {
        let mut sector = [0; SECTOR_BYTES];
        sector[..bytes.len()].copy_from_slice(bytes);
        card.store(root + cluster - 2, sector);

        let entry_byte = cluster as usize * 4;
        let offset = entry_byte % SECTOR_BYTES;
        let next = if cluster == last {
            0x0fff_ffff
        } else {
            cluster + 1
        };
        entries[offset..offset + 4].copy_from_slice(&next.to_le_bytes());
        if offset == SECTOR_BYTES - 4 || cluster == last {
            let lba = fat + (entry_byte / SECTOR_BYTES) as u32;
            card.store(lba, entries);
            card.store(lba + fat_sectors, entries);
            entries = [0; SECTOR_BYTES];
        }
    }
    card
}

fn assert_pcm(nano: &mut Nano, phase: &str) {
    let pcm = nano.drain();
    let probe = nano.playback_probe();
    assert!(nano.codec_unmuted() && probe.tx, "{phase}: {probe:?}");
    assert!(probe.stack_floors_intact, "{phase}: stack guard damaged");
    assert!(
        pcm.len() >= 512 && pcm.len().is_multiple_of(2),
        "{phase}: {} samples",
        pcm.len()
    );
    let offset = (0..256)
        .find(|&frame| sample(frame) == pcm[0])
        .unwrap_or_else(|| {
            panic!(
                "{phase}: PCM starts with {}, outside the internal WAV pattern",
                pcm[0]
            )
        });
    assert!(
        pcm.chunks_exact(2).enumerate().all(|(i, pair)| {
            let left = sample(i + offset);
            pair == [left, -left / 2]
        }),
        "{phase}: PCM differs from the internal WAV",
    );
}

fn gesture(nano: &mut Nano, event: Event, phase: &str) {
    nano.drain();
    nano.input(event);
    let steps = if event == Event::Back { 24 } else { 6 };
    for _ in 0..steps {
        nano.run(1_000_000).unwrap();
        assert_pcm(nano, phase);
    }
}

fn overlay_report(nano: &mut Nano, seq: u16) -> [u32; 6] {
    let mut request = [0; 64];
    request[..2].copy_from_slice(&[1, 0x26]);
    request[2..4].copy_from_slice(&seq.to_le_bytes());
    let reply = nano.device_exchange(&request).unwrap();
    assert_eq!(&reply[..2], &[1, 0xa6]);
    assert_eq!(reply[2..4], request[2..4]);
    assert_eq!(&reply[4..8], b"OVL1");
    core::array::from_fn(|i| u32::from_le_bytes(reply[8 + 4 * i..12 + 4 * i].try_into().unwrap()))
}

#[test]
#[ignore = "requires the linked PLY1 Virtual Nano player ELF"]
fn linked_internal_playback_screen_replacement() {
    use Event::{Back, Rotate, Select};

    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    nano.enable_stack_measurement();
    nano.attach_emmc(internal_track());
    assert!(!nano.board.sd.present(), "leave the removable slot empty");
    nano.device_enumerate().unwrap();

    let mut seq = 1;
    for event in [Select, Select, Rotate(1), Select] {
        control_input(&mut nano, &mut seq, event);
    }
    // The firmware uses the same root heading for both storage sources.
    expect_track(&mut nano, "SD CARD", TITLE);
    assert_eq!(owner(&mut nano), 2);
    nano.input(Select);
    assert!(
        (0..48).any(|_| {
            nano.run(1_000_000).unwrap();
            let pcm = nano.drain();
            nano.codec_unmuted() && pcm.len() >= 512 && pcm.iter().all(|&v| v != 0)
        }),
        "Internal WAV did not start: {:?}",
        nano.playback_probe(),
    );
    nano.drain();
    nano.run(1_000_000).unwrap();
    assert_pcm(&mut nano, "start Internal WAV");
    for phase in ["browse", "Files", "Library", "Home"] {
        gesture(&mut nano, Back, phase);
    }
    gesture(&mut nano, Rotate(3), "highlight Settings");
    for (event, id, phase) in [
        (Select, 1, "open Settings"),
        (Rotate(7), 1, "highlight Equalizer"),
        (Select, 2, "open Equalizer"),
        (Back, 1, "return to Settings"),
    ] {
        let dma_arms = nano.playback_probe().dma_arms;
        gesture(&mut nano, event, phase);
        let report = overlay_report(&mut nano, seq);
        seq += 1;
        let peaks = nano.stack_watermarks().unwrap();
        eprintln!("Internal {phase}: OVL1 {report:?}, {peaks:?}");
        assert_eq!(
            (report[0], report[4], report[5]),
            (id, 1, 0),
            "Internal {phase}: OVL1 (ID, ready, error), full report {report:?}",
        );
        assert!(
            nano.playback_probe().dma_arms > dma_arms,
            "{phase}: no DMA refills"
        );
        assert!((1..=MSP_BYTES - MIN_STACK_FREE_BYTES).contains(&peaks.msp_peak_bytes));
        assert!((1..=PSP_BYTES - MIN_STACK_FREE_BYTES).contains(&peaks.psp_peak_bytes));
        nano.drain();
        nano.run(1_000_000).unwrap();
        assert_pcm(&mut nano, phase);
    }
    // Poison the staged EQ entry with UDF. A stale call would fault, and
    // returning the last Settings ID would hide failed replacement.
    use opendac::playback_store::{BASE, CACHE, HEADER, RUN};
    use opendac_thumb::Bus;
    let entry = BASE + (RUN + CACHE + HEADER) as u32;
    nano.board.write(entry, 2, 0xde00).unwrap();
    gesture(&mut nano, Select, "reject damaged EQ");
    let failed = overlay_report(&mut nano, seq);
    assert_eq!((failed[0], failed[4], failed[5]), (0, 0, 2), "{failed:?}");
    gesture(&mut nano, Back, "recover Settings");
    let recovered = overlay_report(&mut nano, seq + 1);
    assert_eq!((recovered[0], recovered[4], recovered[5]), (1, 1, 0));
    assert_eq!(nano.sd_reads(), 0);
}
