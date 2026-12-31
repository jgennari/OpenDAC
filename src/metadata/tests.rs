extern crate std;

use self::std::{format, vec, vec::Vec};
use super::*;
use core::convert::Infallible;

fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut result = id.to_vec();
    result.extend((payload.len() as u32).to_le_bytes());
    result.extend(payload);
    if payload.len() % 2 == 1 {
        result.push(0);
    }
    result
}

fn wave(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    for item in chunks {
        body.extend(item);
    }
    chunk(b"RIFF", &body)
}

fn info(tags: &[Vec<u8>]) -> Vec<u8> {
    let mut body = b"INFO".to_vec();
    for tag in tags {
        body.extend(tag);
    }
    chunk(b"LIST", &body)
}

fn read(bytes: &[u8], short_limit: usize) -> Result<WaveInfo, InfoError<Infallible>> {
    read_wave_info(bytes.len() as u64, |offset, dst| {
        let bytes = &bytes[offset as usize..];
        let len = dst.len().min(bytes.len()).min(short_limit);
        dst[..len].copy_from_slice(&bytes[..len]);
        Ok(len)
    })
}

#[test]
fn metadata_whitespace_matches_rust_for_every_unicode_scalar() {
    for ch in (0..=0x10ffff).filter_map(char::from_u32) {
        assert_eq!(is_white_space(ch), ch.is_whitespace(), "{ch:?}");
    }

    assert_eq!(
        clean_text_tag("\u{0085}\u{3000}Café 🎵\u{00a0}"),
        Some("Café 🎵")
    );
    assert_eq!(clean_text_tag("\u{0085}\u{3000}"), None);
    assert_eq!(clean_text_tag("Café\u{0085}🎵"), None);
    assert_eq!(
        clean_text_tag("\u{200b}Café\u{feff}"),
        Some("\u{200b}Café\u{feff}")
    );
}

#[test]
fn track_number_uses_only_the_prefix_before_an_ascii_slash() {
    assert_eq!(track_number("7/１２/🎵"), Some(7));
    assert_eq!(track_number("+7"), Some(7));
    assert_eq!(track_number("0/"), Some(0));
    for invalid in ["", "/3", "７/3", "7／3", "7 /3", "65536/3"] {
        assert_eq!(track_number(invalid), None, "{invalid:?}");
    }
}

#[test]
fn info_after_pcm_is_resumable_with_one_read_per_step() {
    let bytes = wave(&[
        chunk(b"data", &[0; 512]),
        chunk(b"LIST", b"adtlignored"),
        info(&[
            chunk(b"INAM", b"  Caf\xc3\xa9 \0ignored"),
            chunk(b"IART", b"Soloist"),
            chunk(b"IPRD", b"Collection"),
            chunk(b"IAAR", b"Various Artists\0"),
            chunk(b"IDIS", b"2/3\0"),
            chunk(b"ITRK", "004\u{00a0}/\u{3000}12".as_bytes()),
            chunk(b"INAM", b"later"),
        ]),
    ]);
    let mut reader = InfoReader::new(bytes.len() as u64);
    assert!(reader.info().is_none());
    loop {
        let mut calls = 0;
        let done = reader
            .step(|offset, dst| {
                calls += 1;
                let offset = offset as usize;
                assert!(!(20..532).contains(&offset));
                let count = dst.len().min(2);
                dst[..count].copy_from_slice(&bytes[offset..offset + count]);
                Ok::<_, Infallible>(count)
            })
            .unwrap();
        assert_eq!(calls, 1);
        if done {
            break;
        }
    }
    assert_eq!(
        reader.info().unwrap().tags(),
        Tags {
            title: "Café",
            artist: "Soloist",
            album: "Collection",
            album_artist: "Various Artists",
            disc: Some(2),
            track: Some(4),
        }
    );
    assert!(reader.step::<Infallible>(|_, _| unreachable!()).unwrap());
}

#[test]
fn missing_invalid_and_oversized_values_leave_usable_tags() {
    assert_eq!(read(&wave(&[]), 8).unwrap().tags(), Tags::default());
    let max_title = [b'x'; MAX_TAG_BYTES];
    let bytes = wave(&[
        info(&[
            chunk(b"INAM", &[b'a'; MAX_TAG_BYTES + 1]),
            chunk(b"IART", b"\xff"),
            chunk(b"IPRD", b"a\x01b"),
            chunk(b"IPRT", b"65536"),
            chunk(b"TRCK", b"0/8"),
            chunk(b"TRCK", b"2/no"),
        ]),
        info(&[
            chunk(b"INAM", &max_title),
            chunk(b"IART", b"Good"),
            chunk(b"ITRK", b"65535"),
        ]),
    ]);
    let tags = read(&bytes, MAX_TAG_BYTES).unwrap();
    assert_eq!(tags.tags().title.as_bytes(), max_title);
    assert_eq!(tags.tags().artist, "Good");
    assert_eq!(tags.tags().album, "");
    assert_eq!(tags.tags().track, Some(65535));
}

#[test]
fn structural_and_source_errors_are_bounded() {
    let bytes = wave(&[info(&[chunk(b"INAM", b"abc")])]);
    for i in 0..bytes.len() {
        assert_eq!(read(&bytes[..i], 8), Err(InfoError::Truncated));
    }
    let mut invalid = bytes.clone();
    invalid[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(read(&invalid, 8), Err(InfoError::InvalidRiff));
    let bytes = b"RIFF\xff\xff\xff\xffWAVEdata\xff\xff\xff\xff";
    let mut reader = InfoReader::new(u64::MAX);
    let mut read_at = |offset: u64, dst: &mut [u8]| {
        dst.copy_from_slice(&bytes[offset as usize..][..dst.len()]);
        Ok::<_, Infallible>(dst.len())
    };
    assert_eq!(reader.step(&mut read_at), Ok(false));
    assert_eq!(reader.step(&mut read_at), Err(InfoError::InvalidRiff));

    let missing_pad = wave(&[chunk(b"LIST", b"INFOINAM\x01\x00\x00\x00a")]);
    assert_eq!(read(&missing_pad, 8), Err(InfoError::InvalidRiff));
    let many = vec![chunk(b"JUNK", b""); MAX_CHUNKS];
    assert!(read(&wave(&many), 12).is_ok());
    assert_eq!(
        read(&wave(&[info(&many)]), 12),
        Err(InfoError::TooManyChunks)
    );

    let mut reader = InfoReader::new(12);
    assert_eq!(reader.step(|_, _| Err(7)), Err(InfoError::Source(7)));
    assert_eq!(
        reader.step(|offset, dst| {
            assert_eq!(offset, 0);
            Ok::<_, Infallible>(dst.len() + 1)
        }),
        Err(InfoError::InvalidReadCount)
    );
    assert_eq!(
        reader.step::<Infallible>(|_, _| unreachable!()),
        Err(InfoError::Failed)
    );
    assert!(reader.info().is_none());
    assert_eq!(
        read_wave_info(12, |_, _| Ok::<_, Infallible>(0)),
        Err(InfoError::Truncated)
    );
}

#[test]
fn grouping_and_play_order_survive_shuffled_insertion() {
    let mut index = Index::<16, 512>::new();
    let compilation = Tags {
        album: "Great Hits",
        album_artist: "Various Artists",
        title: "Twin",
        artist: "Soloist",
        disc: Some(1),
        track: Some(2),
    };
    for (id, tags) in [
        (8, compilation),
        (
            7,
            Tags {
                track: None,
                ..compilation
            },
        ),
        (
            6,
            Tags {
                disc: Some(2),
                track: Some(1),
                ..compilation
            },
        ),
        (
            4,
            Tags {
                artist: "Other Soloist",
                ..compilation
            },
        ),
        (
            3,
            Tags {
                track: Some(1),
                ..compilation
            },
        ),
        (
            2,
            Tags {
                album_artist: "Actual Artist",
                ..compilation
            },
        ),
        (1, Tags::default()),
        (
            5,
            Tags {
                album: "Earlier",
                ..compilation
            },
        ),
        (
            9,
            Tags {
                title: "alpha",
                album: "great hits",
                ..compilation
            },
        ),
    ] {
        index.insert(PathId(id), "untagged.wav", tags).unwrap();
    }
    let album = Album {
        title: "Great Hits",
        artist: "Various Artists",
    };
    assert_eq!(
        index
            .album_tracks(album)
            .map(|t| t.id.0)
            .collect::<Vec<_>>(),
        [3, 4, 8, 7, 6]
    );
    assert_eq!(
        index.artists().collect::<Vec<_>>(),
        ["Actual Artist", "Unknown Artist", "Various Artists"]
    );
    assert_eq!(
        index
            .albums()
            .map(|a| (a.title, a.artist))
            .collect::<Vec<_>>(),
        [
            ("Earlier", "Various Artists"),
            ("Great Hits", "Actual Artist"),
            ("Great Hits", "Various Artists"),
            ("great hits", "Various Artists"),
            ("Unknown Album", "Unknown Artist"),
        ]
    );
    assert_eq!(
        index
            .artist_albums("Various Artists")
            .map(|a| a.title)
            .collect::<Vec<_>>(),
        ["Earlier", "Great Hits", "great hits"]
    );
    assert_eq!(index.artist_albums("Missing").count(), 0);
    let queue = index.album_tracks(album).map(|t| t.id).collect::<Vec<_>>();
    index
        .insert(
            PathId(10),
            "other.wav",
            Tags {
                track: Some(1),
                title: "A",
                ..compilation
            },
        )
        .unwrap();
    assert_eq!(index.album_tracks(album).next().unwrap().id, PathId(10));
    assert_eq!(queue[0], PathId(3));
    assert_eq!(index.track(queue[1]).unwrap().artist, "Other Soloist");
    let untagged = index.track(PathId(1)).unwrap();
    assert_eq!(untagged.title, "untagged.wav");
    assert_eq!(untagged.artist, "Unknown Artist");
    assert_eq!(untagged.album.title, "Unknown Album");
    assert_eq!(
        index.tracks().map(|t| t.id.0).collect::<Vec<_>>(),
        [10, 9, 2, 3, 4, 5, 6, 7, 8, 1]
    );
}

#[test]
fn fallback_names_case_ties_and_maximum_track_number_keep_their_order() {
    let mut index = Index::<8, 256>::new();
    for (id, title, album, artist, disc, track) in [
        (8, "echo", "", "", None, None),
        (
            7,
            "Echo",
            "Unknown Album",
            "Unknown Artist",
            Some(1),
            Some(u16::MAX),
        ),
        (6, "Écho", "", "", Some(1), Some(0)),
        (5, "écho", "", "", Some(2), Some(1)),
        (4, "echo", "", "", Some(0), Some(1)),
        (3, "Echo", "", "unknown artist", None, None),
    ] {
        index
            .insert(
                PathId(id),
                "",
                Tags {
                    title,
                    album,
                    artist,
                    disc,
                    track,
                    ..Tags::default()
                },
            )
            .unwrap();
    }

    let album = Album {
        title: "Unknown Album",
        artist: "Unknown Artist",
    };
    assert_eq!(
        index.artists().collect::<Vec<_>>(),
        ["Unknown Artist", "unknown artist"]
    );
    assert_eq!(
        index.artist_albums(album.artist).collect::<Vec<_>>(),
        [album]
    );
    assert_eq!(
        index
            .album_tracks(album)
            .map(|track| track.id.0)
            .collect::<Vec<_>>(),
        [4, 7, 8, 6, 5]
    );
    assert_eq!(
        index.tracks().map(|track| track.id.0).collect::<Vec<_>>(),
        [3, 7, 4, 8, 6, 5]
    );
    assert_eq!(index.track(PathId(6)).unwrap().track, None);
    assert_eq!(index.track(PathId(7)).unwrap().track, Some(u16::MAX));
}

#[test]
fn text_exhaustion_rolls_back_and_paths_own_identity() {
    let mut index = Index::<2, 20>::new();
    let a = PathId::from_bytes(b"album/a/song.wav");
    let b = PathId::from_bytes(b"album/b/song.wav");
    assert_ne!(a, b);
    index.insert(a, "song.wav", Tags::default()).unwrap();
    assert_eq!(index.text_bytes_used(), 10);
    assert_eq!(
        index.insert(
            b,
            "b",
            Tags {
                artist: "too long for the rest",
                ..Tags::default()
            }
        ),
        Err(IndexError::TextFull)
    );
    assert_eq!(index.text_bytes_used(), 10);
    assert_eq!(index.tracks().count(), 1);
    assert_eq!(index.track(b), None);
    index.insert(b, "song.wav", Tags::default()).unwrap();
    assert_eq!(index.text_bytes_used(), 10);
    assert_eq!(
        index.insert(b, "different", Tags::default()),
        Err(IndexError::DuplicatePath)
    );
    assert_eq!(
        index.insert(PathId(7), "unused", Tags::default()),
        Err(IndexError::Full)
    );
    index.clear();
    assert!(index.is_empty());
    assert_eq!(index.artists().count(), 0);
    assert_eq!(index.albums().count(), 0);
    assert_eq!(index.text_bytes_used(), 0);
    index.insert(a, "new.wav", Tags::default()).unwrap();
    assert_eq!(index.track(a).unwrap().title, "new.wav");
}

#[test]
fn reference_capacity_and_host_measurement() {
    use self::std::time::Instant;

    type BoardIndex = Index<64, 2048>;
    let bytes = wave(&[
        chunk(b"data", &[0; 4096]),
        info(&[
            chunk(b"IART", b"Artist"),
            chunk(b"IPRD", b"Album"),
            chunk(b"ITRK", b"01"),
        ]),
    ]);
    let start = Instant::now();
    for _ in 0..10_000 {
        self::std::hint::black_box(read(&bytes, MAX_TAG_BYTES).unwrap());
    }
    let parse_elapsed = start.elapsed();

    let start = Instant::now();
    for _ in 0..100 {
        let mut index = BoardIndex::new();
        for n in (0..64).rev() {
            let filename = format!("Track {n:02}.wav");
            let album = format!("Album {:02}", n / 8);
            let artist = format!("Artist {:02}", n / 16);
            index
                .insert(
                    PathId(n),
                    &filename,
                    Tags {
                        album: &album,
                        artist: &artist,
                        track: Some(n as u16 % 8 + 1),
                        ..Tags::default()
                    },
                )
                .unwrap();
        }
        assert_eq!(index.len(), 64);
        assert_eq!(index.artists().count(), 4);
        assert_eq!(index.albums().count(), 8);
        assert_eq!(index.text_bytes_used(), 1020);
        assert_eq!(
            index.insert(PathId(64), "extra.wav", Tags::default()),
            Err(IndexError::Full)
        );
        self::std::hint::black_box(&index);
    }
    self::std::println!(
        "Index {} B, InfoReader {} B, WaveInfo {} B, 10000 memory parses {:?}, 100 builds of 64 tracks {:?}",
        size_of::<BoardIndex>(),
        size_of::<InfoReader>(),
        size_of::<WaveInfo>(),
        parse_elapsed,
        start.elapsed()
    );
}

#[test]
fn info_near_maximum_riff_end_skips_pcm_and_resumes_partial_reads() {
    let tags = info(&[chunk(b"INAM", b"Last")]);
    let riff_size = u32::MAX - 1;
    let end = 8 + u64::from(riff_size);
    let info_offset = end - tags.len() as u64;
    let mut prefix = *b"RIFF1234WAVEdata1234";
    prefix[4..8].copy_from_slice(&riff_size.to_le_bytes());
    prefix[16..20].copy_from_slice(&u32::try_from(info_offset - 20).unwrap().to_le_bytes());
    let mut reader = InfoReader::new(end);
    let mut failed_once = false;
    let mut retry = false;
    loop {
        let step = reader.step(|offset, dst| {
            if offset == info_offset + 3 && !failed_once {
                failed_once = true;
                return Err(());
            }
            let source = if offset < prefix.len() as u64 {
                &prefix[offset as usize..]
            } else {
                let tail = offset.checked_sub(info_offset).expect("read PCM");
                &tags[tail as usize..]
            };
            let count = dst.len().min(3);
            dst[..count].copy_from_slice(&source[..count]);
            Ok(count)
        });
        match step {
            Ok(true) => break,
            Ok(false) => {}
            Err(InfoError::Source(())) => retry = true,
            Err(error) => panic!("unexpected parser error {error:?}"),
        }
    }
    assert!(retry);
    assert_eq!(reader.info().unwrap().tags().title, "Last");
}

#[test]
fn prefix_is_bounded_and_matches_complete_info() {
    let bytes = wave(&[
        info(&[
            chunk(b"INAM", b"  Test\0"),
            chunk(b"IART", b"EchoLab"),
            chunk(b"IPRD", b"Scope"),
            chunk(b"ITRK", b"2/10"),
            chunk(b"IDIS", b"1"),
            chunk(b"IAAR", &[b'x'; 129]),
        ]),
        chunk(b"data", &[0; 512]),
    ]);
    assert_eq!(
        Tags::wave_prefix(&bytes[..512]),
        read(&bytes, 8).unwrap().tags()
    );
    for end in 0..512 {
        let _ = Tags::wave_prefix(&bytes[..end]);
    }
    let mut invalid = bytes;
    invalid[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(Tags::wave_prefix(&invalid), Tags::default());
}
