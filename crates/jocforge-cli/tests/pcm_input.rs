// pattern: Imperative Shell
//! Exercises the fixed-layout PCM command with self-generated audio.

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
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
            let value = (i16::try_from(slot).unwrap() + 1) * 230;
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
    let ordered = run(
        directory.path(),
        &[
            "input.wav",
            "roles.ec3",
            "--channel-order",
            "FL,FR,FC,LFE,SL,SR,BL,BR,TFL,TFR,TBL,TBR",
        ],
    );
    assert!(
        ordered.status.success(),
        "{}",
        String::from_utf8_lossy(&ordered.stderr)
    );
    assert_eq!(
        encoded,
        fs::read(directory.path().join("roles.ec3")).unwrap()
    );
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
        assert_eq!(output.stdout.len(), 0);
        assert!(!directory.path().join("out.ec3").exists());
    }
}

#[test]
fn empty_pcm_stdin_does_not_publish_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let encode = |output: &str, input: Stdio| {
        Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .current_dir(root)
            .args(["encode-pcm", "-", output])
            .args([
                "--channel-layout",
                "5.1",
                "--input-format",
                "s16le",
                "--sample-rate",
                "48000",
                "--joc-layout",
                "idx3",
                "--data-rate",
                "1024",
            ])
            .stdin(input)
            .output()
            .unwrap()
    };
    let empty = encode("empty.ec3", Stdio::null());
    assert_eq!(empty.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&empty.stderr);
    assert!(
        stderr.contains("PCM input produced no access units"),
        "{stderr}"
    );
    assert!(!root.join("empty.ec3").exists());
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);

    let pcm = root.join("silent.pcm");
    fs::write(&pcm, vec![0_u8; 1536 * 6 * 2]).unwrap();
    let stdout = encode("-", Stdio::from(fs::File::open(&pcm).unwrap()));
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout.len(), 8192);
    let file = encode("silent.ec3", Stdio::from(fs::File::open(&pcm).unwrap()));
    assert!(
        file.status.success(),
        "{}",
        String::from_utf8_lossy(&file.stderr)
    );
    assert_eq!(fs::read(root.join("silent.ec3")).unwrap(), stdout.stdout);
}

#[test]
fn binary_pipe_emits_a_complete_au_before_eof() {
    let directory = tempfile::tempdir().unwrap();
    let pcm = cue_in_order([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    let settings = [
        "--input-format",
        "s16le",
        "--sample-rate",
        "48000",
        "--channel-layout",
        "7.1.4",
        "--custom-dialnorm",
        "-24",
        "--line-mode-drc-profile",
        "none",
        "--rf-mode-drc-profile",
        "none",
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_jocforge"))
        .current_dir(directory.path())
        .args(["encode-pcm", "-", "-"])
        .args(settings)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let (ready, received) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut first = [0; 4096];
        let result = output.read_exact(&mut first);
        let available = result.is_ok() && first.starts_with(&[0x0b, 0x77]);
        ready.send(available).unwrap();
        let mut bytes = Vec::from(first);
        output.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let lookahead = 7680 * 12 * 2;
    input.write_all(&pcm[..lookahead]).unwrap();
    if received.recv_timeout(Duration::from_secs(45)) != Ok(true) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the PCM pipe did not return the first complete 1024 kbps AU while stdin was open");
    }
    input.write_all(&pcm[lookahead..]).unwrap();
    drop(input);
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = reader.join().unwrap();
    fs::write(directory.path().join("tone.pcm"), &pcm).unwrap();
    let file = run(
        directory.path(),
        &[&["tone.pcm", "tone.ec3"][..], &settings].concat(),
    );
    assert!(
        file.status.success(),
        "{}",
        String::from_utf8_lossy(&file.stderr)
    );
    assert_eq!(bytes, fs::read(directory.path().join("tone.ec3")).unwrap());
    let mut truncated = pcm;
    truncated.pop();
    fs::write(directory.path().join("short.pcm"), truncated).unwrap();
    let failure = run(
        directory.path(),
        &[&["short.pcm", "missing.ec3"][..], &settings].concat(),
    );
    assert!(!failure.status.success());
    assert!(!directory.path().join("missing.ec3").exists());
}

#[test]
fn experimental_stream_requires_opt_in_and_a_candidate_filename() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(
        root.join("in.pcm"),
        cue_in_order([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    )
    .unwrap();
    let settings = [
        "--input-format",
        "s16le",
        "--sample-rate",
        "48000",
        "--channel-layout",
        "7.1.4",
        "--joc-layout",
        "idx1",
        "--total-rate",
        "1664",
        "--custom-dialnorm",
        "-24",
        "--line-mode-drc-profile",
        "none",
        "--rf-mode-drc-profile",
        "none",
    ];
    let rejected = run(root, &[&["in.pcm", "plain.ec3"][..], &settings].concat());
    assert!(!rejected.status.success());
    assert!(!root.join("plain.ec3").exists());
    let rejected = run(
        root,
        &[
            &["in.pcm", "plain.ec3", "--experimental-flat7x"][..],
            &settings,
        ]
        .concat(),
    );
    assert!(!rejected.status.success());
    assert!(!root.join("plain.ec3").exists());
    fs::create_dir(root.join("candidate")).unwrap();
    let admitted = run(
        root,
        &[
            &[
                "in.pcm",
                "candidate/mix.candidate.ec3",
                "--experimental-flat7x",
            ][..],
            &settings,
        ]
        .concat(),
    );
    assert!(
        admitted.status.success(),
        "{}",
        String::from_utf8_lossy(&admitted.stderr)
    );
    let pair = fs::read(root.join("candidate/mix.candidate.ec3")).unwrap();
    assert_ne!(pair.len(), 0);
    for au in pair.chunks_exact(6656) {
        assert_eq!(&au[..2], &[0x0b, 0x77]);
        assert_eq!(&au[2560..2562], &[0x0b, 0x77]);
    }
    assert_eq!(pair.len() % 6656, 0);
}
