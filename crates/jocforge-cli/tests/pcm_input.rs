// pattern: Imperative Shell
//! Exercises the fixed-layout PCM command with self-generated audio.

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_jocforge"))
        .current_dir(directory)
        .arg("encode-pcm")
        .args(arguments)
        .output()
        .unwrap()
}

fn cue_in_order(order: [usize; 12]) -> Vec<u8> {
    // A distinct period and gain per speaker keeps mistaken slot assignments observable.
    let mut bytes = Vec::new();
    for frame in 0..8193 {
        let samples: [i16; 12] = std::array::from_fn(|slot| {
            let period = (slot + 3) * 9;
            let value = (slot as i16 + 1) * 230;
            if frame % period < period / 2 {
                value
            } else {
                -value
            }
        });
        for slot in order {
            bytes.extend(samples[slot].to_le_bytes());
        }
    }
    bytes
}

fn wave_i16(pcm: &[u8], mask: Option<u32>) -> Vec<u8> {
    let sample_bytes = u32::try_from(pcm.len()).unwrap();
    let format_size = if mask.is_some() { 40u32 } else { 16 };
    let mut wave = b"RIFF".to_vec();
    wave.extend((20 + format_size + sample_bytes).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(format_size.to_le_bytes());
    wave.extend(if mask.is_some() { 0xfffeu16 } else { 1 }.to_le_bytes());
    wave.extend(12u16.to_le_bytes());
    wave.extend(48_000u32.to_le_bytes());
    wave.extend((48_000u32 * 24).to_le_bytes());
    wave.extend(24u16.to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    if let Some(mask) = mask {
        wave.extend(22u16.to_le_bytes());
        wave.extend(16u16.to_le_bytes());
        wave.extend(mask.to_le_bytes());
        wave.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    }
    wave.extend(b"data");
    wave.extend(sample_bytes.to_le_bytes());
    wave.extend(pcm);
    wave
}

#[test]
fn wave_and_raw_with_reordered_speakers_encode_identically() {
    let directory = tempfile::tempdir().unwrap();
    let canonical = cue_in_order([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    fs::write(
        directory.path().join("input.wav"),
        wave_i16(&canonical, None),
    )
    .unwrap();
    let masked_order = cue_in_order([0, 1, 2, 3, 6, 7, 4, 5, 8, 9, 10, 11]);
    fs::write(
        directory.path().join("mask.wav"),
        wave_i16(&masked_order, Some(0x2d63f)),
    )
    .unwrap();
    let reordered = cue_in_order([0, 1, 2, 3, 6, 7, 4, 5, 10, 11, 8, 9]);
    fs::write(directory.path().join("input.pcm"), reordered).unwrap();
    let wav = run(
        directory.path(),
        &[
            "input.wav",
            "wave.ec3",
            "--channel-layout",
            "7.1.4",
            "--joc-layout",
            "idx3",
            "--data-rate",
            "1024",
        ],
    );
    assert!(
        wav.status.success(),
        "{}",
        String::from_utf8_lossy(&wav.stderr)
    );
    let raw = run(
        directory.path(),
        &[
            "input.pcm",
            "raw.ec3",
            "--input-format",
            "s16le",
            "--sample-rate",
            "48000",
            "--channel-layout",
            "7.1.4",
            "--channel-order",
            "FL,FR,FC,LFE,BL,BR,SL,SR,TBL,TBR,TFL,TFR",
        ],
    );
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    assert!(wav.stdout.is_empty() && raw.stdout.is_empty());
    let encoded = fs::read(directory.path().join("wave.ec3")).unwrap();
    assert!(encoded.starts_with(&[0x0b, 0x77]));
    assert_eq!(encoded, fs::read(directory.path().join("raw.ec3")).unwrap());
    let inferred = run(directory.path(), &["mask.wav", "mask.ec3"]);
    assert!(
        inferred.status.success(),
        "{}",
        String::from_utf8_lossy(&inferred.stderr)
    );
    assert_eq!(
        encoded,
        fs::read(directory.path().join("mask.ec3")).unwrap()
    );
    let missing_layout = run(directory.path(), &["input.wav", "unspecified.ec3"]);
    assert!(!missing_layout.status.success());
    assert!(!directory.path().join("unspecified.ec3").exists());
}

#[test]
fn invalid_input_options_report_the_error_without_publishing() {
    let directory = tempfile::tempdir().unwrap();
    for (arguments, diagnostic) in [
        (
            &[
                "in.pcm",
                "out.ec3",
                "--channel-layout",
                "7.1.4",
                "--input-format",
                "f32le",
            ][..],
            "--sample-rate",
        ),
        (
            &[
                "in.pcm",
                "out.ec3",
                "--input-format",
                "s16le",
                "--sample-rate",
                "48000",
            ],
            "--channel-layout",
        ),
        (
            &[
                "in.pcm",
                "out.ec3",
                "--channel-layout",
                "7.1.4",
                "--input-format",
                "f32le",
                "--sample-rate",
                "44100",
            ],
            "44100",
        ),
        (
            &[
                "in.wav",
                "out.ec3",
                "--channel-layout",
                "9.1.6",
                "--joc-layout",
                "idx3",
                "--total-rate",
                "1664",
            ],
            "paired JOC layout",
        ),
        (
            &[
                "in.wav",
                "out.ec3",
                "--channel-layout",
                "7.1",
                "--job-xml",
                "adm.xml",
            ],
            "--job-xml",
        ),
    ] {
        let output = run(directory.path(), arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(diagnostic), "{stderr}");
        assert!(output.stdout.is_empty());
        assert!(!directory.path().join("out.ec3").exists());
    }
}
