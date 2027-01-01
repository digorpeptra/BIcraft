//! `compress_datamodel`: the single-threaded `DataModel` framing writer.
#![allow(clippy::indexing_slicing)]

#[path = "../../../testsupport/xpress9_blocks.rs"]
#[allow(dead_code)]
mod blocks;
mod common;

use bicraft_env::deadline::Ends;
use bicraft_xpress9::datamodel::{
    BANNER_SIZE, DEFAULT_CHUNK_SIZE, FINE_CHUNK_SIZE, MAX_CHUNK_SIZE, MultiThreadedHeader,
    SINGLE_THREADED_BANNER_TEXT, compress_with_plan, single_threaded_banner,
};
use bicraft_xpress9::{
    CompressionMode, Encoder, EncoderParams, Error, FramingPlan, Layout, NewBackup, PartReader, PartSource,
    RangedDataModel, StoredBytes, compress_datamodel, decompress_datamodel, decompress_datamodel_reference,
    inspect_datamodel, recompress_datamodel, recompress_datamodel_to,
};
use common::{generate, manifest, read_vector, synthetic_banner};

fn check_round_trip(part: &[u8], input: &[u8]) {
    assert_eq!(decompress_datamodel(part, input.len()).unwrap(), input);
}

#[test]
fn banner_constant_fills_the_banner_field() {
    let banner = single_threaded_banner();
    assert_eq!(banner.len(), BANNER_SIZE);
    assert_eq!(SINGLE_THREADED_BANNER_TEXT.encode_utf16().count(), 50);
    assert_eq!(&banner[100..], &[0, 0], "one UTF-16 NUL after the 50 characters");
    assert_eq!(
        bicraft_xpress9::datamodel::detect_layout(&banner).unwrap(),
        Layout::SingleThreaded
    );
}

#[test]
fn default_plan_is_the_desktop_preset() {
    let plan = FramingPlan::new(None);
    let (params, flags) = EncoderParams::power_bi_desktop();
    assert_eq!(plan.params, params);
    assert_eq!(plan.encoder_flags, flags);
    assert_eq!(plan.chunk_size, DEFAULT_CHUNK_SIZE);
    assert_eq!(plan.banner, single_threaded_banner());
}

#[test]
fn small_inputs_round_trip() {
    for input in [
        Vec::new(),
        vec![42u8],
        generate("text", 1000, 7),
        generate("mixed", 150_000, 8),
    ] {
        let part = compress_datamodel(&input, None).unwrap();
        assert_eq!(&part[..BANNER_SIZE], &single_threaded_banner()[..]);
        let info = inspect_datamodel(&part).unwrap();
        assert_eq!(info.layout, Layout::SingleThreaded);
        assert_eq!(info.total_uncompressed, input.len() as u64);
        assert_eq!(info.chunks.len(), input.len().div_ceil(DEFAULT_CHUNK_SIZE));
        check_round_trip(&part, &input);
        // deterministic for a given input
        assert_eq!(compress_datamodel(&input, None).unwrap(), part);
    }
}

#[test]
fn chunks_share_one_session() {
    let input = generate("mixed", 300_000, 11);
    let plan = FramingPlan {
        chunk_size: 64 << 10,
        ..FramingPlan::new(None)
    };
    let part = compress_with_plan(&input, &plan).unwrap();
    let info = inspect_datamodel(&part).unwrap();
    assert_eq!(info.sessions, 1);
    assert_eq!(info.chunks.len(), 5);
    let sizes: Vec<u32> = info.chunks.iter().map(|c| c.uncompressed_size).collect();
    assert_eq!(sizes, [65536, 65536, 65536, 65536, 300_000 - 4 * 65536]);
    let blocks: Vec<_> = info.chunks.iter().flat_map(|c| c.blocks.iter()).collect();
    let indices: Vec<u32> = blocks.iter().map(|b| b.block_index).collect();
    assert_eq!(indices, (0..indices.len() as u32).collect::<Vec<_>>());
    assert!(
        blocks
            .iter()
            .all(|b| b.session_signature == blocks[0].session_signature)
    );
    check_round_trip(&part, &input);
}

#[test]
fn plan_follows_a_sample() {
    // a sample written with unusual settings and a non-default chunk size
    let input = generate("struct", 200_000, 12);
    let params = EncoderParams {
        max_stream_length: 0,
        mtf_entry_count: 2,
        lookup_depth: 2,
        window_size_log2: 18,
        optimization_level: 0,
        ptr_min_match_length: 3,
        mtf_min_match_length: 3,
    };
    let sample_plan = FramingPlan {
        banner: synthetic_banner(false),
        params,
        encoder_flags: 0,
        chunk_size: 96 << 10,
        ..FramingPlan::new(None)
    };
    let sample = compress_with_plan(&input, &sample_plan).unwrap();
    let info = inspect_datamodel(&sample).unwrap();
    assert_eq!(info.banner, synthetic_banner(false));

    let plan = FramingPlan::new(Some(&info));
    assert_eq!(
        plan.banner,
        synthetic_banner(false),
        "a single-threaded banner is copied"
    );
    assert_eq!(plan.chunk_size, 96 << 10);
    assert_eq!(plan.params.window_size_log2, 18);
    assert_eq!(plan.params.mtf_entry_count, 2);
    assert_eq!(plan.params.ptr_min_match_length, 3);
    assert_eq!(plan.params.mtf_min_match_length, 3);

    let other = generate("text", 250_000, 13);
    let part = compress_datamodel(&other, Some(&info)).unwrap();
    let out = inspect_datamodel(&part).unwrap();
    assert_eq!(out.banner, info.banner);
    assert_eq!(out.chunks.len(), other.len().div_ceil(96 << 10));
    assert_eq!(
        out.chunks[0].blocks[0].flags & !0x1fff,
        info.chunks[0].blocks[0].flags & !0x1fff,
        "same window, MTF and minimum-match flags"
    );
    check_round_trip(&part, &other);
}

#[test]
fn multithreaded_or_bare_samples_still_give_the_single_threaded_layout() {
    let input = generate("text", 70_000, 14);
    let multi = manifest().into_iter().find(|v| v.kind == "dm_multi").unwrap();
    let info = inspect_datamodel(&read_vector(&multi)).unwrap();
    assert_eq!(info.layout, Layout::MultiThreaded);
    let plan = FramingPlan::new(Some(&info));
    assert_eq!(plan.banner, single_threaded_banner());
    // 32 KiB in the sample is outside the accepted range
    assert_eq!(plan.chunk_size, DEFAULT_CHUNK_SIZE);
    let part = compress_datamodel(&input, Some(&info)).unwrap();
    assert_eq!(inspect_datamodel(&part).unwrap().layout, Layout::SingleThreaded);
    check_round_trip(&part, &input);

    let mut abf = vec![0xff, 0xfe];
    for u in "STREAM_STORAGE_SIGNATURE_)!@#$%^&*(".encode_utf16() {
        abf.extend(u.to_le_bytes());
    }
    abf.resize(4096, 0);
    let bare = inspect_datamodel(&abf).unwrap();
    assert!(bare.banner.is_empty());
    let part = compress_datamodel(&abf, Some(&bare)).unwrap();
    assert_eq!(&part[..BANNER_SIZE], &single_threaded_banner()[..]);
    check_round_trip(&part, &abf);
}

#[test]
fn bad_plans_are_errors() {
    let input = [1u8, 2, 3];
    let mut plan = FramingPlan::new(None);
    plan.banner.pop();
    assert!(matches!(
        compress_with_plan(&input, &plan),
        Err(Error::BadArgument(_))
    ));
    let mut plan = FramingPlan::new(None);
    plan.chunk_size = 0;
    assert!(matches!(
        compress_with_plan(&input, &plan),
        Err(Error::BadArgument(_))
    ));
    let mut plan = FramingPlan::new(None);
    plan.params.window_size_log2 = 30;
    assert!(compress_with_plan(&input, &plan).is_err());
}

/// F3 (docs/dev/checks.md, "What the readers cap"): the sizes the chunk envelopes declare are checked against the limit
/// before anything is decoded, so a small part claiming a huge backup fails at once.
#[test]
fn declared_sizes_are_checked_before_decoding() {
    let input = vec![0u8; 1 << 20];
    let part = compress_datamodel(&input, None).unwrap();
    assert!(part.len() < 4096, "zeros compress well: {}", part.len());
    assert_eq!(decompress_datamodel(&part, 1 << 20).unwrap(), input);
    assert_eq!(
        decompress_datamodel(&part, (1 << 20) - 1),
        Err(Error::LimitExceeded((1 << 20) - 1))
    );
    // Inflate the first chunk's declared size: refused from the envelope, not after decoding.
    let mut lying = part.clone();
    lying[BANNER_SIZE..BANNER_SIZE + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        inspect_datamodel(&lying).unwrap().total_uncompressed,
        u64::from(u32::MAX)
    );
    assert_eq!(
        decompress_datamodel(&lying, 1 << 30),
        Err(Error::LimitExceeded(1 << 30))
    );
}

/// The part with each block's session signature (word 5) and header CRC (word 7) zeroed.
fn mask_signatures(part: &[u8]) -> Vec<u8> {
    let info = inspect_datamodel(part).unwrap();
    let mut v = part.to_vec();
    for c in &info.chunks {
        let mut at = c.offset + 8;
        for b in &c.blocks {
            v[at + 20..at + 24].fill(0);
            v[at + 28..at + 32].fill(0);
            at += b.block_size();
        }
    }
    v
}

/// Checks the single-session invariants: one signature, block indices 0, 1, 2, ...
fn assert_one_session(part: &[u8]) {
    let info = inspect_datamodel(part).unwrap();
    assert_eq!(info.layout, Layout::SingleThreaded);
    let blocks: Vec<_> = info.chunks.iter().flat_map(|c| c.blocks.iter()).collect();
    let indices: Vec<u32> = blocks.iter().map(|b| b.block_index).collect();
    assert_eq!(indices, (0..indices.len() as u32).collect::<Vec<_>>());
    assert!(
        blocks
            .iter()
            .all(|b| b.session_signature == blocks[0].session_signature)
    );
}

#[test]
fn default_mode_is_fast() {
    assert_eq!(FramingPlan::new(None).mode, CompressionMode::Fast);
    assert_eq!(FramingPlan::new(None).threads, 0);
    let input = generate("mixed", 150_000, 21);
    let plan = FramingPlan {
        chunk_size: 32 << 10,
        ..FramingPlan::new(None)
    };
    assert_eq!(
        compress_with_plan(&input, &plan).unwrap(),
        compress_with_plan(&input, &plan.clone().with_mode(CompressionMode::Fast)).unwrap()
    );
}

/// The exact mode is the C encoder's stream: the `dm_single` vector (written by the upstream C
/// code, one session across chunks) comes back byte for byte apart from the signatures.
#[test]
fn exact_mode_matches_the_c_oracle() {
    let v = manifest().into_iter().find(|v| v.kind == "dm_single").unwrap();
    let input = generate(&v.gen_name, v.size, v.seed);
    let plan = FramingPlan {
        banner: synthetic_banner(false),
        params: v.params,
        encoder_flags: 0,
        chunk_size: v.chunk,
        mode: CompressionMode::Exact,
        threads: 0,
        fine: None,
    };
    let ours = compress_with_plan(&input, &plan).unwrap();
    let expected = read_vector(&v);
    assert_eq!(ours.len(), expected.len());
    assert!(mask_signatures(&ours) == mask_signatures(&expected));
}

#[test]
fn fast_mode_does_not_depend_on_the_thread_count() {
    let input = generate("mixed", 700_000, 22);
    for mode in [CompressionMode::Balanced, CompressionMode::Fast] {
        let plan = FramingPlan {
            chunk_size: 64 << 10,
            ..FramingPlan::new(None).with_mode(mode)
        };
        let reference = compress_with_plan(
            &input,
            &FramingPlan {
                threads: 1,
                ..plan.clone()
            },
        )
        .unwrap();
        for threads in [0, 2, 3, 8, 64] {
            let part = compress_with_plan(
                &input,
                &FramingPlan {
                    threads,
                    ..plan.clone()
                },
            )
            .unwrap();
            assert!(part == reference, "{mode:?} with {threads} threads");
        }
        assert_eq!(inspect_datamodel(&reference).unwrap().chunks.len(), 11);
        assert_one_session(&reference);
        check_round_trip(&reference, &input);
    }
}

/// The fast mode looks for no matches where it finds few, and for them again after: texts between long
/// stretches of noise take about what they take alone, and all reads back, whatever the lengths.
#[test]
fn fast_mode_finds_matches_after_noise() {
    let text = generate("struct", 700_000, 31);
    let alone = compress_datamodel(&text, None).unwrap().len();
    for noise in [1, 40_000, 300_001, 1_100_000] {
        let noise = generate("random", noise, 32);
        let input = [
            &noise[..],
            &text,
            &noise,
            &text[..50_000],
            &noise[..noise.len() / 2],
        ]
        .concat();
        let part = compress_datamodel(&input, None).unwrap();
        check_round_trip(&part, &input);
        let rest = noise.len() * 5 / 2 + 50_000;
        // (the short text again, in a block that is noise but for it, is written as the noise is)
        let short = 50_000;
        assert!(
            part.len() < alone + alone / 5 + rest + rest / 50 + 5_000 + short,
            "{} bytes, {alone} for the texts alone and {rest} beside them",
            part.len()
        );
    }
}

#[test]
fn modes_agree_on_a_single_chunk() {
    // one chunk, no history: the balanced mode runs the very encoder of the exact mode
    let input = generate("struct", 300_000, 23);
    let plan = FramingPlan::new(None);
    let exact = compress_with_plan(&input, &plan.clone().with_mode(CompressionMode::Exact)).unwrap();
    let balanced = compress_with_plan(&input, &plan.clone().with_mode(CompressionMode::Balanced)).unwrap();
    assert_eq!(balanced, exact);
    // the fast mode searches less deeply: a different (valid) stream
    let fast = compress_datamodel(&input, None).unwrap();
    assert_ne!(fast, exact);
    check_round_trip(&fast, &input);
}

#[test]
fn fast_chunks_reach_back_into_earlier_chunks() {
    // four copies of 64 KiB of noise: every chunk after the first is one long match into the
    // chunk before it, which only the primed history makes reachable (the shallow search of
    // `Fast` does not find matches that far back in noise)
    let block = generate("random", 64 << 10, 24);
    let input = block.repeat(4);
    for mode in [CompressionMode::Exact, CompressionMode::Balanced] {
        let plan = FramingPlan {
            chunk_size: 64 << 10,
            ..FramingPlan::new(None).with_mode(mode)
        };
        let part = compress_with_plan(&input, &plan).unwrap();
        assert!(
            part.len() < block.len() + block.len() / 8,
            "{mode:?}: {} bytes",
            part.len()
        );
        assert_one_session(&part);
        check_round_trip(&part, &input);
    }
}

#[test]
fn fast_mode_round_trips_odd_shapes() {
    let inputs = [
        vec![9u8],
        generate("text", 5, 31),
        generate("mixed", (64 << 10) + 1, 32),
        generate("zeros", 300_000, 33),
        generate("random", 200_000, 34),
    ];
    for input in &inputs {
        for (chunk, window) in [(64 << 10, 16), (100_000, 18), (DEFAULT_CHUNK_SIZE, 22)] {
            let mut plan = FramingPlan::new(None);
            plan.chunk_size = chunk;
            plan.params.window_size_log2 = window;
            let part = compress_with_plan(input, &plan).unwrap();
            assert_one_session(&part);
            check_round_trip(&part, input);
        }
    }
}

#[test]
fn prime_must_follow_start_session() {
    let (params, flags) = EncoderParams::power_bi_desktop();
    let mut enc = Encoder::with_flags(22, flags).unwrap();
    assert!(enc.prime(b"history").is_err(), "no session yet");
    enc.start_session(&params, 1).unwrap();
    enc.compress(b"some input", false).unwrap();
    assert!(enc.prime(b"history").is_err(), "data already attached");
    enc.start_session(&params, 1).unwrap();
    enc.prime(b"history").unwrap();
}

/// G17 regression: Desktop 2.158's engine refuses a single-threaded part whose chunks hold more
/// than 2 MiB (2 MiB + 1 byte already fails to load), so the writer refuses such plans and never
/// takes a larger chunk size from a sample (`docs/formats/xpress9.md` §6).
#[test]
fn chunks_never_exceed_two_mebibytes() {
    let input = generate("text", 10_000, 15);
    let mut plan = FramingPlan::new(None);
    plan.chunk_size = MAX_CHUNK_SIZE;
    assert!(compress_with_plan(&input, &plan).is_ok());
    plan.chunk_size = MAX_CHUNK_SIZE + 1;
    assert!(matches!(
        compress_with_plan(&input, &plan),
        Err(Error::BadArgument(_))
    ));
    // a multithreaded sample with 4 MiB chunks: the writer keeps 2 MiB
    let info = bicraft_xpress9::DataModelInfo {
        layout: Layout::MultiThreaded,
        banner: Vec::new(),
        multithreaded_header: Some(MultiThreadedHeader {
            main_chunks_per_thread: 1,
            prefix_chunks_per_thread: 1,
            prefix_thread_count: 1,
            main_thread_count: 1,
            chunk_uncompressed_size: 4 << 20,
        }),
        chunks: Vec::new(),
        sessions: 0,
        total_uncompressed: 0,
        trailing_bytes: 0,
    };
    assert_eq!(FramingPlan::new(Some(&info)).chunk_size, DEFAULT_CHUNK_SIZE);
    // and the 2 MiB of Desktop's own samples are kept
    let mut two = info.clone();
    if let Some(h) = two.multithreaded_header.as_mut() {
        h.chunk_uncompressed_size = 2 << 20;
    }
    assert_eq!(FramingPlan::new(Some(&two)).chunk_size, 2 << 20);
}

/// The ranges of `new` that hold the bytes `old` has at the same place, in steps of 1 KiB.
fn same_ranges(old: &[u8], new: &[u8]) -> Vec<std::ops::Range<usize>> {
    let mut same: Vec<std::ops::Range<usize>> = Vec::new();
    for at in (0..new.len()).step_by(1024) {
        let end = (at + 1024).min(new.len());
        if old.get(at..end) != Some(&new[at..end]) {
            continue;
        }
        match same.last_mut() {
            Some(r) if r.end == at => r.end = end,
            _ => same.push(at..end),
        }
    }
    same
}

/// The new version of `part` (which holds `old`), checked to decode to `new`; the chunks copied, of
/// how many.
fn recompressed(part: &[u8], old: &[u8], new: &[u8]) -> (Vec<u8>, (usize, usize)) {
    let info = inspect_datamodel(part).unwrap();
    let same = same_ranges(old, new);
    let whole =
        recompress_datamodel(&part, &info, NewBackup::Whole(new), &same, None, &Ends::default()).unwrap();
    let read = |r: std::ops::Range<usize>| Ok(new[r].to_vec());
    let ranged = NewBackup::Ranges(new.len(), &read);
    assert_eq!(
        recompress_datamodel(&part, &info, ranged, &same, None, &Ends::default()).unwrap(),
        whole
    );
    // what is said to be read no more is not
    let gone = std::sync::atomic::AtomicUsize::new(0);
    let read = |r: std::ops::Range<usize>| {
        assert!(gone.load(std::sync::atomic::Ordering::SeqCst) <= r.start, "{r:?}");
        Ok(new[r].to_vec())
    };
    let done = |at: usize| {
        gone.fetch_max(at, std::sync::atomic::Ordering::SeqCst);
    };
    let once = NewBackup::Once {
        len: new.len(),
        read: &read,
        done: &done,
    };
    assert_eq!(
        recompress_datamodel(&part, &info, once, &same, None, &Ends::default()).unwrap(),
        whole
    );
    // (the last chunk is said to be written too, but for the window before what would follow)
    assert!(gone.into_inner() + bicraft_xpress9::datamodel::PARALLEL_HISTORY >= new.len());
    check_round_trip(&whole.0, new);
    // what every reader of the format sees: one session, read front to back
    assert_one_session(&whole.0);
    assert_eq!(decompress_datamodel_reference(&whole.0, new.len()).unwrap(), new);
    whole
}

/// Versions of `old`: its start and end changed, its middle, cut short, grown, moved by a page.
fn versions(old: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let n = old.len();
    let mut out = vec![("nothing changed", old.to_vec())];
    for (what, places) in [
        ("the start", vec![0]),
        ("the end", vec![n - 1]),
        ("both ends", vec![7, n - 9]),
        ("the middle", vec![n / 2, n / 2 + 1]),
    ] {
        let mut v = old.to_vec();
        for p in places {
            v[p] ^= 0x5a;
        }
        out.push((what, v));
    }
    out.push(("cut", old[..n - n / 5].to_vec()));
    out.push(("grown", [old, &generate("text", 100_000, 99)].concat()));
    out.push(("moved", [&[1; 4096], old].concat()));
    out
}

#[test]
fn a_new_version_copies_what_did_not_change() {
    let old = generate("mixed", 1_500_000, 41);
    let mut plan = FramingPlan::new(None);
    plan.chunk_size = 64 << 10;
    plan.params.window_size_log2 = 18;
    let part = compress_with_plan(&old, &plan).unwrap();
    let info = inspect_datamodel(&part).unwrap();
    for (what, new) in versions(&old) {
        let (out, (copied, chunks)) = recompressed(&part, &old, &new);
        // the very part a compression of the whole writes
        assert!(out == compress_datamodel(&new, Some(&info)).unwrap(), "{what}");
        match what {
            "nothing changed" => assert_eq!(copied, chunks),
            "moved" => assert_eq!(copied, 0),
            _ => assert!(
                copied * 2 > chunks && copied < chunks,
                "{what}: {copied} of {chunks}"
            ),
        }
    }
}

/// The chunks that hold bytes of the fine ranges are cut, and no others; a new version copies those that did not change. A
/// part written without them keeps its own chunks where nothing changed, and has the fine ones of the new bytes.
#[test]
fn fine_ranges_are_cut_so_again_and_copied() {
    let old = generate("mixed", 15_000_000, 46);
    let fine = vec![6_000_000..9_000_000, 2_100_000..2_100_001];
    let sizes = |part: &[u8]| -> Vec<usize> {
        let chunks = inspect_datamodel(part).unwrap().chunks;
        chunks.iter().map(|c| c.uncompressed_size as usize).collect()
    };
    let plan = FramingPlan::new(None);
    let part = compress_with_plan(&old, &plan.clone().with_fine(Some(fine.clone()))).unwrap();
    check_round_trip(&part, &old);
    assert_eq!(decompress_datamodel_reference(&part, old.len()).unwrap(), old);
    let (big, cut) = (DEFAULT_CHUNK_SIZE, vec![FINE_CHUNK_SIZE; 8]);
    let as_cut = [vec![big], cut.clone(), cut.repeat(3), vec![big, big]].concat();
    assert_eq!(sizes(&part)[..as_cut.len()], as_cut);
    let info = inspect_datamodel(&part).unwrap();
    assert_eq!(FramingPlan::new(Some(&info)).chunk_size, DEFAULT_CHUNK_SIZE);

    let mut new = old.clone();
    new[14_900_000] ^= 1;
    let same = same_ranges(&old, &new);
    let again = |part: &[u8], fine: &[std::ops::Range<usize>]| {
        let info = inspect_datamodel(part).unwrap();
        recompress_datamodel(
            &part,
            &info,
            NewBackup::Whole(&new),
            &same,
            Some(fine.to_vec()),
            &Ends::default(),
        )
        .unwrap()
    };
    let (next, (copied, chunks)) = again(&part, &fine);
    assert!(next == compress_with_plan(&new, &plan.clone().with_fine(Some(fine.clone()))).unwrap());
    assert_eq!(copied, chunks - 1);

    let whole = compress_with_plan(&old, &plan).unwrap();
    let (next, (copied, _)) = again(
        &whole,
        &[fine[0].clone(), fine[1].clone(), 14_800_000..14_950_000],
    );
    assert_eq!(copied, 7);
    assert_eq!(sizes(&next)[..8], [vec![big; 7], vec![FINE_CHUNK_SIZE]].concat());
    check_round_trip(&next, &new);
}

/// Counts the reads of a part.
struct Counted<'a>(&'a [u8], &'a std::sync::atomic::AtomicUsize);
struct CountedReader<'a>(&'a [u8], &'a std::sync::atomic::AtomicUsize);

impl PartSource for Counted<'_> {
    fn size(&self) -> usize {
        self.0.len()
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        Ok(Box::new(CountedReader(self.0, self.1)))
    }
}

impl PartReader for CountedReader<'_> {
    fn read(&self, at: usize, buf: &mut [u8]) -> Result<(), Error> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0.read(at, buf)
    }
}

/// A part of several groups is opened by a few reads whatever its chunks, gives every range right, and so does a new version
/// whose chunks were copied from it. One whose lengths are damaged gives no other bytes.
#[test]
fn a_part_that_says_its_lengths_is_listed_where_it_is_read() {
    let n = 70_000_000;
    let piece = generate("random", 1_048_576 + 12_345, 47);
    let old: Vec<u8> = piece.iter().copied().cycle().take(n).collect();
    let fine = vec![0..3_000_000, 33_000_000..45_000_000, n - 2_000_000..n];
    let plan = FramingPlan::new(None).with_fine(Some(fine.clone()));
    let part = compress_with_plan(&old, &plan).unwrap();
    let mut new = old.clone();
    new[40_000_000] ^= 1;
    let same = same_ranges(&old, &new);
    let info = inspect_datamodel(&part).unwrap();
    let next = recompress_datamodel(
        &part.as_slice(),
        &info,
        NewBackup::Whole(&new),
        &same,
        Some(fine),
        &Ends::default(),
    );
    let next = next.unwrap().0;
    assert!(next == compress_with_plan(&new, &plan).unwrap());
    assert_eq!(decompress_datamodel_reference(&next, n).unwrap(), new);

    let reads = std::sync::atomic::AtomicUsize::new(0);
    let read = || reads.load(std::sync::atomic::Ordering::Relaxed);
    let ranged = RangedDataModel::new(Counted(&next, &reads)).unwrap();
    assert_eq!(ranged.len(), n);
    assert!(
        read() * 2 < info.chunks.len(),
        "{} reads of {} chunks",
        read(),
        info.chunks.len()
    );
    let mut from = 1usize;
    for round in 0..60 {
        from = from
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695);
        let at = from % n;
        let r = at..(at + [3, 70_000, 5_000_000][round % 3]).min(n);
        assert!(ranged.read(r.clone()).unwrap() == new[r.clone()], "{r:?}");
    }
    assert!(ranged.read(0..n).unwrap() == new && ranged.said_right());

    let info = inspect_datamodel(&next).unwrap();
    for (i, c) in info.chunks.iter().enumerate().step_by(7) {
        for bit in (i % 9..101).step_by(9) {
            let mut bad = next.clone();
            bad[c.offset + 8 + 32 + bit / 8] ^= 1 << (bit % 8);
            let at = 39_900_000..40_100_000;
            if let Ok(ranged) = RangedDataModel::new(bad.as_slice())
                && ranged.len() == n
                && let Ok(read) = ranged.read(at.clone())
            {
                assert!(read == new[at], "bit {bit} of the chunk at {}", c.offset);
            }
        }
    }
}

/// Bytes alike 2^20 further: the distance a chunk starts with that a length then changes. The encoder may take a match there,
/// and the chunk says no length then.
#[test]
fn a_chunk_whose_matches_are_at_its_first_distances_reads_back() {
    let plan = FramingPlan::new(None).with_fine(Some(Vec::new()));
    let piece = generate("random", 1 << 20, 48);
    let input: Vec<u8> = piece.iter().copied().cycle().take(5_000_000).collect();
    let part = compress_with_plan(&input, &plan).unwrap();
    check_round_trip(&part, &input);
    assert_eq!(decompress_datamodel_reference(&part, input.len()).unwrap(), input);
    let ranged = RangedDataModel::new(part.as_slice()).unwrap();
    assert!(ranged.read(0..input.len()).unwrap() == input && ranged.said_right());

    // over 32 MiB, every length is said all the same: the part is not listed whole
    let input: Vec<u8> = piece.iter().copied().cycle().take(70_000_000).collect();
    let part = compress_with_plan(&input, &plan).unwrap();
    let reads = std::sync::atomic::AtomicUsize::new(0);
    let ranged = RangedDataModel::new(Counted(&part, &reads)).unwrap();
    let chunks = inspect_datamodel(&part).unwrap().chunks.len();
    assert!(reads.load(std::sync::atomic::Ordering::Relaxed) * 2 < chunks);
    assert!(ranged.read(0..input.len()).unwrap() == input && ranged.said_right());
}

/// A part whose blocks say a checksum and no length, as versions up to 0.16 wrote them, saved again by one that says
/// lengths: what is copied decodes to the same bytes and still says its checksum. Bytes that come again 2^20 further have
/// matches at the very distances whose bits change.
#[test]
fn a_part_of_before_takes_lengths_or_stays_as_it_was() {
    let piece = generate("random", 1 << 20, 49);
    let alike: Vec<u8> = piece.iter().copied().cycle().take(5_000_000).collect();
    let zeros = vec![0u8; 5_000_000];
    for old in [alike, zeros, generate("mixed", 40_000_000, 50)] {
        let part = compress_datamodel(&old, None).unwrap();
        let mut new = old.clone();
        *new.last_mut().unwrap() ^= 1;
        let same = same_ranges(&old, &new);
        let info = inspect_datamodel(&part).unwrap();
        let small = Some(Vec::new());
        let (next, (copied, _)) = recompress_datamodel(
            &part,
            &info,
            NewBackup::Whole(&new),
            &same,
            small,
            &Ends::default(),
        )
        .unwrap();
        assert!(copied > 0);
        assert!(decompress_datamodel(&next, new.len()).unwrap() == new);
        assert!(decompress_datamodel_reference(&next, new.len()).unwrap() == new);
        let ranged = RangedDataModel::new(next.as_slice()).unwrap();
        assert!(ranged.read(0..new.len()).unwrap() == new && ranged.said_right());
    }
}

/// By default a part is written as Power BI Desktop was seen to open it, whatever the one stored: a new version of a part
/// that has small chunks and lengths is the one written from the whole, and nothing of these is left in it.
#[test]
fn a_part_with_small_chunks_saved_by_default_is_as_before() {
    for len in [5_000_000, 40_000_000] {
        let old = generate("mixed", len, 51);
        let small = FramingPlan::new(None).with_fine(Some(vec![2_500_000..2_600_000, 0..0]));
        let part = compress_with_plan(&old, &small).unwrap();
        let mut new = old.clone();
        *new.last_mut().unwrap() ^= 1;
        let (next, _) = recompressed(&part, &old, &new);
        assert!(next == compress_datamodel(&new, None).unwrap());
        let chunks = inspect_datamodel(&next).unwrap().chunks;
        let whole =
            |c: &bicraft_xpress9::datamodel::ChunkInfo| c.uncompressed_size as usize == DEFAULT_CHUNK_SIZE;
        assert!(chunks.iter().rev().skip(1).all(whole));
    }
}

/// Parts as other writers make them: one encoder over the whole, so that every chunk reaches back a
/// window; groups of chunks, each its own session.
#[test]
fn chunks_of_other_writers_are_copied_into_one_session() {
    let old = generate("struct", 1_500_000, 42);
    let mut plan = FramingPlan::new(None).with_mode(CompressionMode::Exact);
    plan.chunk_size = 64 << 10;
    plan.params.window_size_log2 = 18;
    let exact = compress_with_plan(&old, &plan).unwrap();

    let mut multi = synthetic_banner(true);
    let chunks: Vec<&[u8]> = old.chunks(64 << 10).collect();
    let per = 4;
    let threads = chunks.len() / per;
    let old_multi = chunks[..threads * per].concat();
    for x in [per, 0, 0, threads, 64 << 10] {
        multi.extend((x as u64).to_le_bytes());
    }
    let mut encoder = Encoder::with_flags(18, plan.encoder_flags).unwrap();
    for (i, group) in chunks[..threads * per].chunks(per).enumerate() {
        encoder.start_session(&plan.params, i as u64).unwrap();
        for c in group {
            let body = encoder.compress(c, true).unwrap();
            multi.extend((c.len() as u32).to_le_bytes());
            multi.extend((body.len() as u32).to_le_bytes());
            multi.extend(body);
        }
    }
    check_round_trip(&multi, &old_multi);

    for (part, old) in [(&exact, &old), (&multi, &old_multi)] {
        for (what, new) in versions(old) {
            let (_, (copied, chunks)) = recompressed(part, old, &new);
            assert!(
                what == "moved" || copied * 2 > chunks,
                "{what}: {copied} of {chunks}"
            );
        }
    }
}

/// Chunks that did not change but repeat one that did: as stored they would read back its new bytes.
#[test]
fn a_chunk_that_reaches_back_to_a_changed_one_is_compressed_again() {
    let chunk = 64 << 10;
    let old = generate("random", chunk, 44).repeat(12);
    let mut plan = FramingPlan::new(None).with_mode(CompressionMode::Exact);
    plan.chunk_size = chunk;
    plan.params.window_size_log2 = 18;
    let part = compress_with_plan(&old, &plan).unwrap();
    assert!(
        part.len() < chunk * 2,
        "each chunk is a match into the one before"
    );
    let mut new = old.clone();
    new[5 * chunk..6 * chunk].copy_from_slice(&generate("random", chunk, 45));
    let (_, (copied, chunks)) = recompressed(&part, &old, &new);
    // the changed one, and the window of four after it
    assert_eq!((copied, chunks), (12 - 5, 12));
}

/// A part that is not the one inspected any more is an error, not a part of other bytes.
#[test]
fn a_stored_part_that_changed_is_an_error() {
    let old = generate("mixed", 600_000, 43);
    let mut plan = FramingPlan::new(None);
    plan.chunk_size = 64 << 10;
    plan.params.window_size_log2 = 16;
    let part = compress_with_plan(&old, &plan).unwrap();
    let info = inspect_datamodel(&part).unwrap();
    let all = same_ranges(&old, &old);
    let again = |part: &[u8]| {
        recompress_datamodel(&part, &info, NewBackup::Whole(&old), &all, None, &Ends::default())
    };
    assert_eq!(again(&part).unwrap().0, part);
    let at = info.chunks[4].offset;
    for place in [at, at + 5, at + 8 + 20] {
        let mut other = part.clone();
        other[place] ^= 1;
        assert!(again(&other).is_err(), "{place}");
    }
    assert!(again(&part[..part.len() - 1]).is_err());
}

/// What is written is read back by every reader, for bytes drawn at each size around a limit of the writer: a chunk
/// that is compressed on its own, a block of literals of eight bits each, a full chunk, and data that compresses more
/// or less than where these literals begin.
#[test]
fn drawn_parts_read_back_around_every_limit() {
    let mut round = 0u64;
    let mut check = |len: usize, noise: u64, chunk_size: usize| {
        round += 1;
        let what = format!("{len} bytes, noise {noise}, chunks of {chunk_size}");
        let input = blocks::drawn(len, noise, 1_000 + round);
        let plan = FramingPlan {
            chunk_size,
            ..FramingPlan::new(None)
        };
        let part = compress_with_plan(&input, &plan).unwrap();
        assert!(
            decompress_datamodel_reference(&part, len).unwrap() == input,
            "ported: {what}"
        );
        assert!(decompress_datamodel(&part, len).unwrap() == input, "fast: {what}");
        let ranged = RangedDataModel::new(part.as_slice()).unwrap();
        assert!(
            ranged.read(len / 3..len).unwrap() == input[len / 3..],
            "ranges: {what}"
        );
        assert!(ranged.read(0..len).unwrap() == input, "the whole range: {what}");
        assert!(ranged.said_right(), "checksums: {what}");
    };
    // literals of eight bits each: from 64 KiB on, by how much the bytes compress
    for len in [0, 1, 255, 65_535, 65_536, 65_537, 65_791, 65_792, 65_793] {
        for noise in [0, 150, 185, 200, 215, 256] {
            check(len, noise, DEFAULT_CHUNK_SIZE);
        }
    }
    // the chunks around their size, whatever it is: that of the file replaced may be small (G950)
    let large = 1 << 20;
    for chunk in [64 << 10, 200_000, large - 1, large, large + 1, MAX_CHUNK_SIZE] {
        for len in [chunk - 1, chunk, chunk + 1, chunk + 65_536] {
            check(len, 120 + 130 * (len as u64 % 2), chunk);
        }
    }
}

/// The files of a backup that stay and move as tables are given new rows: what moved is copied too, every reader gives the
/// new bytes back, and the version after that one copies them again where they now are.
#[test]
fn files_that_moved_are_copied_where_they_go() {
    const CHUNK: usize = 64 << 10;
    let mut seed = 77u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (seed >> 33) as usize % n
    };
    let kinds = ["random", "struct", "mixed"];
    let file = |next: &mut dyn FnMut(usize) -> usize| {
        let size = 1 + next(9 * CHUNK);
        generate(kinds[next(3)], size, next(1 << 20) as u64)
    };
    let mut files: Vec<(usize, Vec<u8>)> = (0..12).map(|i| (i, file(&mut next))).collect();
    let whole = |files: &[(usize, Vec<u8>)]| files.iter().flat_map(|(_, b)| b.clone()).collect::<Vec<u8>>();
    let places = |files: &[(usize, Vec<u8>)]| {
        let mut at = 0;
        let place = |(id, b): &(usize, Vec<u8>)| {
            at += b.len();
            (*id, at - b.len()..at)
        };
        files.iter().map(place).collect::<Vec<_>>()
    };
    let plan = FramingPlan {
        chunk_size: CHUNK,
        ..FramingPlan::new(None)
    };
    let mut part = compress_with_plan(&whole(&files), &plan).unwrap();
    let mut moved_and_copied = 0;
    for round in 0..14 {
        let before = places(&files);
        // (one round in three changes a file where it is, as a metadata save does: nothing moves)
        if round % 3 == 2 {
            let at = files.len() - 1;
            let size = files[at].1.len();
            files[at] = (1_000 + round, generate("random", size, round as u64));
        } else {
            files.remove(next(files.len() / 2));
            files.push((1_000 + round, file(&mut next)));
        }
        let (mut same, mut moved) = (Vec::new(), Vec::new());
        for (id, now) in places(&files) {
            match before.iter().find(|(b, _)| *b == id) {
                Some((_, was)) if *was == now => same.push(now),
                Some((_, was)) => moved.push((now.start, was.clone())),
                None => {}
            }
        }
        // (the ranges that follow one another are one, as a caller gives them)
        same = same
            .into_iter()
            .fold(Vec::new(), |mut all: Vec<std::ops::Range<usize>>, r| {
                match all.last_mut() {
                    Some(last) if last.end == r.start => last.end = r.end,
                    _ => all.push(r),
                }
                all
            });
        moved = moved.into_iter().fold(
            Vec::new(),
            |mut all: Vec<(usize, std::ops::Range<usize>)>, (at, r)| {
                match all.last_mut() {
                    Some((from, last)) if last.end == r.start && *from + last.len() == at => last.end = r.end,
                    _ => all.push((at, r)),
                }
                all
            },
        );
        let new = whole(&files);
        let info = inspect_datamodel(&part).unwrap();
        let give = |moved: &[(usize, std::ops::Range<usize>)]| {
            let mut out = Vec::new();
            let stored = StoredBytes { same: &same, moved };
            let ends = Ends::default();
            let copied = recompress_datamodel_to(
                &part,
                &info,
                NewBackup::Whole(&new),
                &stored,
                None,
                &ends,
                &mut out,
            );
            (out, copied.unwrap())
        };
        let (out, (copied, chunks)) = give(&moved);
        check_round_trip(&out, &new);
        assert!(
            decompress_datamodel_reference(&out, new.len()).unwrap() == new,
            "round {round}"
        );
        let ranged = RangedDataModel::new(out.as_slice()).unwrap();
        assert!(ranged.read(new.len() / 3..new.len()).unwrap() == new[new.len() / 3..]);
        assert_one_session(&out);
        let info = inspect_datamodel(&out).unwrap();
        assert!(info.chunks.iter().all(|c| c.uncompressed_size as usize <= CHUNK));
        assert_eq!(FramingPlan::new(Some(&info)).chunk_size, CHUNK);
        // at most the chunks at the two ends of what moved, and those of the file that came
        let came = files.last().unwrap().1.len().div_ceil(CHUNK);
        if round % 3 == 2 {
            assert!(
                chunks - copied <= came + 1,
                "round {round}: {copied} copied of {chunks}"
            );
        }
        moved_and_copied += copied - give(&[]).1.0;
        drop(ranged);
        part = out;
    }
    assert!(
        moved_and_copied > 100,
        "{moved_and_copied} chunks copied that had moved"
    );
}

/// G438: a last chunk of one byte, or of a few, reads back whatever comes before it.
#[test]
fn a_last_chunk_of_one_byte_is_one_byte() {
    for mode in [
        CompressionMode::Exact,
        CompressionMode::Balanced,
        CompressionMode::Fast,
    ] {
        let plan = FramingPlan {
            chunk_size: 64 << 10,
            ..FramingPlan::new(None).with_mode(mode)
        };
        for kind in ["zeros", "struct", "random"] {
            let input = match kind {
                "zeros" => vec![0; (128 << 10) + 9],
                kind => generate(kind, (128 << 10) + 9, 5),
            };
            for more in 0..9 {
                let input = &input[..(128 << 10) + more];
                let part = compress_with_plan(input, &plan).unwrap();
                check_round_trip(&part, input);
                assert!(decompress_datamodel_reference(&part, input.len()).unwrap() == input);
            }
        }
    }
}
