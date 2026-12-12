// pattern: Imperative Shell
use std::io::{self, Cursor, Read, Seek};

use jocforge_domain::frontend::channel_scene::{ChannelLayout, SpeakerRole};
use jocforge_io::pcm::fixed_layout::{
    PcmContainer, PcmReader, PcmSampleFormat, pcm_resource_sha256,
};
use sha2::{Digest, Sha256};

fn layout(name: &str) -> ChannelLayout {
    name.parse().unwrap()
}

fn wave_format(tag: u16, channels: u16, bits: u16, extension: Option<(u16, u32)>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let align = channels * (bits / 8);
    bytes.extend(extension.map_or(tag, |_| 0xfffe).to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(48_000u32.to_le_bytes());
    bytes.extend((48_000 * u32::from(align)).to_le_bytes());
    bytes.extend(align.to_le_bytes());
    bytes.extend(bits.to_le_bytes());
    if let Some((valid, mask)) = extension {
        bytes.extend(22u16.to_le_bytes());
        bytes.extend(valid.to_le_bytes());
        bytes.extend(mask.to_le_bytes());
        bytes.extend(u32::from(tag).to_le_bytes());
        bytes.extend([0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    }
    bytes
}

fn chunk(id: [u8; 4], size: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend(size.to_le_bytes());
    bytes.extend(payload);
    if payload.len() % 2 == 1 {
        bytes.push(0);
    }
    bytes
}

fn wave(id: [u8; 4], format: &[u8], samples: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend(u32::MAX.to_le_bytes());
    bytes.extend(b"WAVE");
    let large = id != *b"RIFF";
    if large {
        let mut sizes = 0u64.to_le_bytes().to_vec();
        sizes.extend((samples.len() as u64).to_le_bytes());
        sizes.extend(0u64.to_le_bytes()); // optional frame count
        sizes.extend(1u32.to_le_bytes());
        sizes.extend(b"JUNK");
        sizes.extend(3u64.to_le_bytes());
        bytes.extend(chunk(*b"ds64", 40, &sizes));
    }
    bytes.extend(chunk(*b"JUNK", if large { u32::MAX } else { 3 }, b"pad"));
    bytes.extend(chunk(*b"fmt ", format.len() as u32, format));
    let size = if large {
        u32::MAX
    } else {
        samples.len() as u32
    };
    bytes.extend(chunk(*b"data", size, samples));
    let riff_size = (bytes.len() - 8) as u64;
    if large {
        bytes[20..28].copy_from_slice(&riff_size.to_le_bytes());
    } else {
        bytes[4..8].copy_from_slice(&(riff_size as u32).to_le_bytes());
    }
    bytes
}

fn raw(source: impl Read, format: PcmSampleFormat) -> io::Result<PcmReader<impl Read>> {
    let layout = layout("5.1");
    PcmReader::raw(source, format, 48_000, layout, layout.speakers())
}

#[test]
fn signed_integer_formats_normalize_once_and_keep_physical_slots() {
    for (format, bits) in [
        (PcmSampleFormat::S16Le, 16),
        (PcmSampleFormat::S24Le, 24),
        (PcmSampleFormat::S32Le, 32),
    ] {
        let scale = 1i64 << (bits - 1);
        let words = [-scale, -scale / 2, -1, 0, 1, scale - 1];
        let bytes: Vec<u8> = words
            .iter()
            .flat_map(|word| word.to_le_bytes()[..format.bytes_per_sample()].to_vec())
            .collect();
        let mut reader = raw(bytes.as_slice(), format).unwrap();
        assert_eq!(reader.frame_count(), None);
        assert_eq!(reader.container(), PcmContainer::Raw);
        assert_eq!(reader.valid_bits(), bits);
        let actual = reader.read_frames(1).unwrap();
        let expected = words.map(|word| (word as f64 / scale as f64) as f32);
        assert_eq!(actual, expected);
        assert_eq!(reader.read_frames(1).unwrap(), Vec::<f32>::new());
    }
}

#[test]
fn float_bits_match_in_raw_and_wave_and_invalid_samples_retire_the_reader() {
    let values = [-0.0, 0.0, f32::from_bits(1), 0.12, -1.0, 1.0];
    let bytes: Vec<_> = values.into_iter().flat_map(f32::to_le_bytes).collect();
    let expected = values.map(f32::to_bits);
    let mut reader = raw(bytes.as_slice(), PcmSampleFormat::F32Le).unwrap();
    let output = reader.read_frames(64).unwrap();
    assert!(output.into_iter().map(f32::to_bits).eq(expected));
    for ext in [None, Some((32, 0x60f))] {
        let source = wave(*b"RIFF", &wave_format(3, 6, 32, ext), &bytes);
        let mut reader = PcmReader::wave(Cursor::new(source), layout("5.1"), None).unwrap();
        assert_eq!(reader.format(), PcmSampleFormat::F32Le);
        assert!(
            reader
                .read_frames(8)
                .unwrap()
                .into_iter()
                .map(f32::to_bits)
                .eq(expected)
        );
    }
    for invalid in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1.000_001,
        -1.000_001,
    ] {
        let mut invalid_frame = bytes.clone();
        invalid_frame[4..8].copy_from_slice(&invalid.to_le_bytes());
        invalid_frame.extend(&bytes);
        let mut reader = raw(invalid_frame.as_slice(), PcmSampleFormat::F32Le).unwrap();
        assert!(reader.read_frames(1).is_err());
        assert!(reader.read_frames(1).is_err());
    }
}

#[test]
fn wave_mask_controls_physical_order_and_detects_conflicting_declarations() {
    use SpeakerRole::{BackLeft, BackRight, SideLeft, SideRight};
    let surround = layout("7.1");
    let format = wave_format(1, 8, 16, Some((16, 0x63f)));
    let source = wave(*b"RIFF", &format, &[0; 16]);
    let reader = PcmReader::wave(Cursor::new(&source), surround, None).unwrap();
    assert_eq!(
        &reader.scene().order()[4..],
        [BackLeft, BackRight, SideLeft, SideRight]
    );
    assert!(PcmReader::wave(Cursor::new(&source), surround, Some(surround.speakers())).is_err());
    assert!(PcmReader::wave(Cursor::new(&source), layout("5.1.2"), None).is_err());
    let rear_source = wave(*b"RIFF", &wave_format(1, 6, 16, Some((16, 0x3f))), &[0; 12]);
    let reader = PcmReader::wave(Cursor::new(rear_source), layout("5.1"), None).unwrap();
    assert_eq!(&reader.scene().order()[4..], [BackLeft, BackRight]);
    for mask in [0x40f, 0x30f, 0x4f, 0x8000_020f] {
        let source = wave(*b"RIFF", &wave_format(1, 6, 16, Some((16, mask))), &[0; 12]);
        assert!(PcmReader::wave(Cursor::new(source), layout("5.1"), None).is_err());
    }
}

#[test]
fn maskless_wave_honors_explicit_order_or_the_named_layout() {
    for name in [
        "5.1", "7.1", "5.1.2", "5.1.4", "7.1.2", "7.1.4", "7.1.6", "9.1.4", "9.1.6",
    ] {
        let layout = layout(name);
        let count = layout.speakers().len();
        let mut order = layout.speakers().to_vec();
        order.reverse();
        for extension in [None, Some((24, 0))] {
            let format = wave_format(1, count as u16, 24, extension);
            let source = wave(*b"RIFF", &format, &vec![0; count * 3]);
            let reader = PcmReader::wave(Cursor::new(&source), layout, None).unwrap();
            assert_eq!(reader.scene().order(), layout.speakers());
            let reader = PcmReader::wave(Cursor::new(&source), layout, Some(&order)).unwrap();
            assert_eq!(reader.scene().order(), order);
            let inferred =
                PcmReader::wave_with_layout(Cursor::new(&source), None, Some(&order)).unwrap();
            assert_eq!(inferred.scene().layout(), layout);
            assert_eq!(inferred.scene().order(), order);
            assert!(
                PcmReader::wave_with_layout(Cursor::new(&source), None, Some(&order[1..])).is_err()
            );
        }
    }
}

#[test]
fn only_a_complete_nonzero_speaker_mask_can_identify_the_layout() {
    for (name, mask) in [
        ("5.1", 0x60f_u32),
        ("5.1", 0x3f),
        ("7.1", 0x63f),
        ("5.1.4", 0x2d60f),
        ("7.1.4", 0x2d63f),
    ] {
        let channels = mask.count_ones() as u16;
        let format = wave_format(1, channels, 16, Some((16, mask)));
        let bytes = wave(*b"RIFF", &format, &vec![0; 2 * usize::from(channels)]);
        let input = PcmReader::wave_with_layout(Cursor::new(bytes), None, None).unwrap();
        assert_eq!(input.scene().layout(), layout(name));
    }
    for extension in [None, Some((16, 0)), Some((16, 0x6c3))] {
        let bytes = wave(*b"RIFF", &wave_format(1, 6, 16, extension), &[0; 12]);
        assert!(PcmReader::wave_with_layout(Cursor::new(bytes), None, None).is_err());
    }
}

#[test]
fn wave_extensible_valid_bits_are_left_aligned_and_padding_is_checked() {
    let format = wave_format(1, 6, 32, Some((24, 0x60f)));
    let samples = [i32::MIN, -(1 << 30), -256, 0, 256, i32::MAX - 255];
    let mut payload: Vec<_> = samples.into_iter().flat_map(i32::to_le_bytes).collect();
    for id in [*b"RIFF", *b"RF64", *b"BW64"] {
        let source = wave(id, &format, &payload);
        let mut reader = PcmReader::wave(Cursor::new(source), layout("5.1"), None).unwrap();
        assert_eq!(reader.container(), PcmContainer::Wave);
        assert_eq!(reader.valid_bits(), 24);
        assert_eq!(reader.frame_count(), Some(1));
        assert_eq!(
            reader.read_frames(256).unwrap(),
            [
                -1.0,
                -0.5,
                -1.0 / 8_388_608.0,
                0.0,
                1.0 / 8_388_608.0,
                8_388_607.0 / 8_388_608.0
            ]
        );
        assert_eq!(reader.read_frames(1).unwrap(), Vec::<f32>::new());
    }
    payload[4] = 1;
    let source = wave(*b"RIFF", &format, &payload);
    let mut reader = PcmReader::wave(Cursor::new(source), layout("5.1"), None).unwrap();
    assert!(reader.read_frames(1).is_err());
}

#[test]
fn malformed_extents_subformats_and_partial_frames_are_rejected() {
    let format = wave_format(1, 6, 24, Some((24, 0x60f)));
    let mut invalid_inputs = Vec::new();
    for offset in [8, 16, 20, 28, 44, 48, 52] {
        let mut input = wave(*b"RF64", &format, &[0; 18]);
        input[offset] ^= 1;
        invalid_inputs.push(input);
    }
    for (offset, value) in [
        (4, 1),
        (8, 1),
        (12, 17),
        (16, 25),
        (18, 0),
        (18, 25),
        (24, 3),
        (39, 0),
    ] {
        let mut malformed = format.clone();
        malformed[offset] = value;
        invalid_inputs.push(wave(*b"RIFF", &malformed, &[0; 18]));
    }
    let mut truncated = wave(*b"BW64", &format, &[0; 18]);
    truncated.pop();
    invalid_inputs.extend([truncated, vec![0; 7], wave(*b"RIFF", &format, &[0; 17])]);
    for input in invalid_inputs {
        assert!(PcmReader::wave(Cursor::new(input), layout("5.1"), None).is_err());
    }
    for len in [1, 2, 17, 19] {
        let mut reader = raw(Cursor::new(vec![0; len]), PcmSampleFormat::S24Le).unwrap();
        assert!(reader.read_frames(8).is_err());
    }
    let layout = layout("5.1");
    assert!(
        PcmReader::raw(
            io::empty(),
            PcmSampleFormat::S16Le,
            44_100,
            layout,
            layout.speakers()
        )
        .is_err()
    );
}

struct FragmentedInput<'a>(&'a [u8], bool);

impl Read for FragmentedInput<'_> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        self.1 = !self.1;
        if self.1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = 5.min(target.len());
        self.0.read(&mut target[..n])
    }
}

#[test]
fn a_reader_handles_fragmented_input_short_eof_and_bounded_large_requests() {
    let source = vec![0; 12 * 4097];
    let mut reader = raw(FragmentedInput(&source, false), PcmSampleFormat::S16Le).unwrap();
    assert!(reader.read_frames(0).is_err());
    assert_eq!(reader.read_frames(usize::MAX).unwrap().len(), 4096 * 6);
    assert_eq!(reader.read_frames(256).unwrap().len(), 6);
    assert_eq!(reader.read_frames(1).unwrap(), Vec::<f32>::new());
}

#[test]
fn hash_covers_entire_container_and_rewinds_the_handle() {
    let input = wave(*b"BW64", &wave_format(1, 6, 16, None), &[0; 12]);
    let mut source = Cursor::new(&input);
    source.set_position(60);
    let digest: [u8; 32] = Sha256::digest(&input).into();
    assert_eq!(pcm_resource_sha256(&mut source).unwrap(), digest);
    assert_eq!(source.stream_position().unwrap(), 0);
}

#[test]
fn bw64_ignores_ds64_dummy_words_but_rf64_checks_sample_count() {
    let format = wave_format(1, 6, 16, None);
    let samples = [0x00, 0x40].repeat(6);
    for dummy in [2_u64, 1_u64 << 32] {
        let mut bytes = wave(*b"BW64", &format, &samples);
        bytes[36..44].copy_from_slice(&dummy.to_le_bytes());
        let mut reader = PcmReader::wave(Cursor::new(&bytes), layout("5.1"), None).unwrap();
        assert_eq!(reader.frame_count(), Some(1));
        assert_eq!(reader.read_frames(1).unwrap(), [0.5; 6]);

        bytes[..4].copy_from_slice(b"RF64");
        assert!(PcmReader::wave(Cursor::new(bytes), layout("5.1"), None).is_err());
    }
}

#[test]
fn short_rf64_and_bw64_sizes_accept_zero_or_matching_ds64_entries() {
    for id in [*b"RF64", *b"BW64"] {
        let mut bytes = wave(id, &wave_format(1, 6, 16, None), &[0; 12]);
        let riff_size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
        let data = bytes.len() - 16;
        bytes[data..data + 4].copy_from_slice(&12_u32.to_le_bytes());
        for (riff, samples, expected) in [
            (u64::from(riff_size), 12_u64, true),
            (0, 0, true),
            (u64::from(riff_size) + 1, 12, false),
            (u64::from(riff_size), 11, false),
        ] {
            bytes[20..28].copy_from_slice(&riff.to_le_bytes());
            bytes[28..36].copy_from_slice(&samples.to_le_bytes());
            assert_eq!(
                PcmReader::wave(Cursor::new(&bytes), layout("5.1"), None).is_ok(),
                expected
            );
        }
    }
}

/// Simulates an RF64/BW64 header followed by a large, silent PCM extent.
struct SparseWave {
    header: Cursor<Vec<u8>>,
    length: u64,
}

impl Seek for SparseWave {
    fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
        let position = match position {
            io::SeekFrom::End(delta) => io::SeekFrom::Start(
                self.length
                    .checked_add_signed(delta)
                    .ok_or(io::ErrorKind::InvalidInput)?,
            ),
            other => other,
        };
        self.header.seek(position)
    }
}

impl Read for SparseWave {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.header.position() < self.header.get_ref().len() as u64 {
            return self.header.read(bytes);
        }
        let remaining = self.length.saturating_sub(self.header.position());
        let n = remaining.min(bytes.len() as u64) as usize;
        bytes[..n].fill(0);
        self.header.set_position(self.header.position() + n as u64);
        Ok(n)
    }
}

#[test]
fn rf64_and_bw64_resolve_extents_above_four_gib_without_reading_the_payload() {
    let frames = u64::from(u32::MAX) / 12 + 2;
    for id in [*b"RF64", *b"BW64"] {
        let mut header = wave(id, &wave_format(1, 6, 16, None), &[]);
        let data_len = frames * 12;
        let length = header.len() as u64 + data_len;
        header[20..28].copy_from_slice(&(length - 8).to_le_bytes());
        header[28..36].copy_from_slice(&data_len.to_le_bytes());
        header[36..44].copy_from_slice(&frames.to_le_bytes());
        let source = SparseWave {
            header: Cursor::new(header),
            length,
        };
        let mut reader = PcmReader::wave(source, layout("5.1"), None).unwrap();
        assert_eq!(reader.frame_count(), Some(frames));
        assert_eq!(reader.read_frames(1).unwrap(), [0.0; 6]);
    }
}
