// pattern: Imperative Shell
//! One callback of original synthetic ADM audio, followed by four cached drains.
use std::{fs, process::Command};

#[path = "support/synthetic_adm.rs"]
mod synthetic_adm;

#[test]
fn object_numeric_xml_whitespace_preserves_the_bitstream() {
    fn cue_with_numbers(pad: &str) -> Vec<u8> {
        let cue = synthetic_adm::synthetic_cue(64);
        let mut wave = cue[..12].to_vec();
        let mut chunks = &cue[12..];
        while !chunks.is_empty() {
            let size = u32::from_le_bytes(chunks[4..8].try_into().unwrap()) as usize;
            let end = 8 + size + size % 2;
            if &chunks[..4] == b"axml" {
                let xml = std::str::from_utf8(&chunks[8..8 + size]).unwrap()
                    .replace(r#"<position coordinate="X">0</position>"#, &format!(r#"<position coordinate="X">{pad}0{pad}</position>"#))
                    .replace(r#"<jumpPosition interpolationLength="0">"#, &format!(r#"<width>{pad}0.125{pad}</width><depth>{pad}0.125{pad}</depth><height>{pad}0.125{pad}</height><diffuse>{pad}0{pad}</diffuse><jumpPosition interpolationLength="{pad}0{pad}">"#));
                wave.extend(b"axml");
                wave.extend(u32::try_from(xml.len()).unwrap().to_le_bytes());
                wave.extend(xml.as_bytes());
                if xml.len() % 2 != 0 {
                    wave.push(0);
                }
            } else {
                wave.extend(&chunks[..end]);
            }
            chunks = &chunks[end..];
        }
        let riff_size = u32::try_from(wave.len() - 8).unwrap();
        wave[4..8].copy_from_slice(&riff_size.to_le_bytes());
        wave
    }

    let encode = |pad| {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("cue.wav");
        let output = dir.path().join("cue.ec3");
        fs::write(&input, cue_with_numbers(pad)).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .arg("encode")
            .arg(input)
            .arg(&output)
            .args(["--data-rate", "384"])
            .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        fs::read(output).unwrap()
    };
    let compact = encode("");
    assert_eq!(compact.len(), 3072);
    assert_eq!(encode("\r\n \t"), compact);
}

#[test]
fn first_cached_drain_may_still_be_a_priming_callback() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cue.wav");
    fs::write(&input, synthetic_adm::synthetic_cue(32)).unwrap();
    let output = dir.path().join("cue.ec3");
    let run = Command::new(env!("CARGO_BIN_EXE_jocforge"))
        .arg("encode")
        .arg(input)
        .arg(&output)
        .args(["--data-rate", "384"])
        .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let au = fs::read(output).unwrap();
    assert_eq!(au.len(), 1536); // One complete 32 ms access unit at 384 kbps.
    assert_eq!(&au[..2], &[0x0b, 0x77]);
    assert_eq!(
        usize::from(u16::from_be_bytes([au[2], au[3]]) & 0x7ff) + 1,
        au.len() / 2
    );
}

#[test]
fn classic_and_extensible_pcm24_encode_the_same_adm() {
    let encode = |wav: Vec<u8>| {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("cue.wav");
        let output = dir.path().join("cue.ec3");
        fs::write(&input, wav).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .arg("encode")
            .arg(input)
            .arg(&output)
            .args(["--data-rate", "384", "--joc-layout", "idx3"])
            .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        fs::read(output).unwrap()
    };
    let classic = encode(synthetic_adm::synthetic_cue(96));
    let extensible = encode(synthetic_adm::synthetic_cue_with_extensible_fmt(96, true));
    assert_eq!(classic.len(), 3 * 1536);
    assert_eq!(extensible, classic);
}

#[test]
fn cancelling_from_the_last_encoding_update_does_not_publish() {
    use jocforge::encode_request::{EncodePhase, EncodeRequestError, encode_staged_file};
    use jocforge_application::meter_source_bridge::{CodecRateProfile, JocReconstructionLayout};
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cue.wav");
    let output = dir.path().join("cue.ec3");
    fs::write(&input, synthetic_adm::synthetic_cue(32)).unwrap();
    let cancelled = AtomicBool::new(false);

    let result = encode_staged_file(
        &input,
        &output,
        CodecRateProfile::Kbps384,
        JocReconstructionLayout::ExistingSelectedFivePointOne,
        &|phase, done, total| {
            if matches!(phase, EncodePhase::Encoding) && done == total {
                cancelled.store(true, Ordering::Relaxed);
            }
        },
        &cancelled,
    );

    assert!(cancelled.load(Ordering::Relaxed));
    assert!(
        matches!(result, Err(EncodeRequestError::Cancelled)),
        "{result:?}"
    );
    assert!(!output.exists());
}

#[test]
fn relative_loudness_cache_override_stays_under_the_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cue.wav");
    fs::write(&input, synthetic_adm::synthetic_cue(32)).unwrap();
    let fallback = dir.path().join("default-cache");
    let run = |name| {
        let output = dir.path().join(name);
        let result = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .current_dir(dir.path())
            .arg("encode")
            .arg(&input)
            .arg(&output)
            .args(["--data-rate", "384"])
            .env("JOCFORGE_CACHE_DIR", "./project-cache")
            .env("LOCALAPPDATA", &fallback)
            .env("HOME", &fallback)
            .env("XDG_CACHE_HOME", &fallback)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(result.status.success(), "{log}");
        (fs::read(output).unwrap(), log)
    };

    let (cold, _) = run("cold.ec3");
    let requested = dir.path().join("project-cache");
    assert!(
        fs::read_dir(&requested).is_ok_and(|entries| entries.flatten().any(|entry| entry
            .path()
            .is_dir()
            && entry
                .file_name()
                .to_string_lossy()
                .starts_with("adm-loudness-"))),
        "explicit cache root was not used: {}",
        requested.display()
    );
    let (warm, log) = run("warm.ec3");
    assert!(log.contains("Loudness cache hit"), "{log}");
    assert_eq!(cold, warm);
    assert!(
        !fallback.exists(),
        "the default cache must remain untouched"
    );
}

#[test]
fn xml_pair_preflight_matches_encoded_budget() {
    use jocforge::encode_request::{SubstreamPlan, encode_xml_substream_layout};
    use jocforge_application::meter_source_bridge::JocReconstructionLayout;

    // Capture the public API's printed report without changing the production interface.
    if std::env::var_os("JOCFORGE_TEST_XML_PAIR").is_none() {
        let run = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env("JOCFORGE_TEST_XML_PAIR", "1")
            .output()
            .unwrap();
        let report = String::from_utf8(run.stdout).unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            report.contains("aggregate_rate_kbps=1152\nframe_bytes=4608\n"),
            "{report}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let (job, xml) = synthetic_xml_job(dir.path());
    fs::write(&job, xml.replace("<data_rate>1024", "<data_rate>384")).unwrap();
    let output = dir.path().join("out/mix.candidate.ec3");
    let layout = JocReconstructionLayout::Flat7x;
    for preflight in [true, false] {
        encode_xml_substream_layout(
            &job,
            layout,
            layout.default_emdf_signalling(),
            preflight,
            SubstreamPlan::flat7x_pair(768, 384).unwrap(),
        )
        .unwrap();
        assert_eq!(output.exists(), !preflight);
    }
    let stream = fs::read(output).unwrap();
    assert!(!stream.is_empty());
    assert_eq!(stream.len() % 4608, 0);
    for unit in stream.chunks_exact(4608) {
        assert_eq!(&unit[..2], &[0x0b, 0x77]);
        assert_eq!(&unit[3072..3074], &[0x0b, 0x77]);
    }
}

fn synthetic_xml_job(dir: &std::path::Path) -> (std::path::PathBuf, String) {
    let vectors: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../jocforge-domain/tests/fixtures/job_configuration/job-configuration-vectors.json"
    ))
    .unwrap();
    let out = dir.join("out");
    fs::create_dir(&out).unwrap();
    fs::write(dir.join("input.wav"), synthetic_adm::synthetic_cue(64)).unwrap();
    let xml_path = |p: &std::path::Path| {
        p.to_str()
            .unwrap()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
    };
    let job = dir.join("job.xml");
    let xml = vectors["config_cases"][0]["input_xml"]
        .as_str()
        .unwrap()
        .replacen(
            "<path>fixture</path>",
            &format!("<path>{}</path>", xml_path(dir)),
            1,
        )
        .replace(
            "<path>fixture</path>",
            &format!("<path>{}</path>", xml_path(&out)),
        )
        .replace("out.ec3", "mix.candidate.ec3");
    (job, xml)
}

#[test]
fn xml_downmix_reaches_both_ac3_core_paths() {
    for args in [
        &["--joc-layout", "flat7x"][..],
        &["--joc-layout", "idx0", "--carriage", "legacy-ac3"][..],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (job, xml) = synthetic_xml_job(dir.path());
        let out = dir.path().join("out");
        let xml = xml
            .replace("<data_rate>1024", "<data_rate>640")
            .replace(
                "<preferred_downmix_mode>loro",
                "<preferred_downmix_mode>ltrt-pl2",
            )
            .replace("<ltrt_center_mix_level>-3", "<ltrt_center_mix_level>+3")
            .replace(
                "<ltrt_surround_mix_level>-3",
                "<ltrt_surround_mix_level>-4.5",
            )
            .replace("<loro_center_mix_level>-3", "<loro_center_mix_level>-1.5")
            .replace(
                "<loro_surround_mix_level>-3",
                "<loro_surround_mix_level>-inf",
            );
        fs::write(&job, xml).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .args(["encode", "--job-xml"])
            .arg(job)
            .args(args)
            .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stream = fs::read(out.join("mix.candidate.ec3")).unwrap();
        assert_eq!(stream.len(), 2 * 5120);
        for au in stream.chunks_exact(5120) {
            assert_eq!(&au[..2], &[0x0b, 0x77]);
            assert_eq!(au[5] >> 3, 6); // alternate AC-3 BSI
            let mut pos = if au[7] & 4 == 0 { 62 } else { 70 }; // after optional compr
            let mut bits = |n: usize| -> u8 {
                let value =
                    (pos..pos + n).fold(0, |v, i| (v << 1) | ((au[i / 8] >> (7 - i % 8)) & 1));
                pos += n;
                value
            };
            assert_eq!(bits(5), 0b00111); // no langcode/audprod; copyright, original, xbsi1
            // Annex D order: dmixmod, Lt/Rt center and surround, Lo/Ro center and surround.
            assert_eq!(
                [bits(2), bits(3), bits(3), bits(3), bits(3)],
                [3, 0, 5, 3, 7]
            );
        }
    }
}

#[test]
fn leqa_measures_a_burst_in_the_last_half_block() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let xml: serde_json::Value = serde_json::from_str(include_str!(
        "../../jocforge-domain/tests/fixtures/job_configuration/job-configuration-vectors.json"
    ))
    .unwrap();
    let xml = xml["config_cases"][0]["input_xml"]
        .as_str()
        .unwrap()
        .replace(
            "<path>fixture</path>",
            &format!("<path>{}</path>", path.display()),
        )
        .replace(">1770-4<", ">LeqA<")
        .replace(">1024<", ">384<");
    let job = path.join("job.xml");
    let dialnorm = |ms: usize, source_start: usize| {
        let output = format!("out-{ms}-{source_start}.ec3");
        fs::write(&job, xml.replace("out.ec3", &output)).unwrap();
        let mut cue = synthetic_adm::synthetic_cue(ms);
        // The original fixture's final chunk is interleaved PCM24, 11 channels.
        let data_offset = cue.len() - ms * 48 * 33;
        assert_eq!(&cue[data_offset - 8..data_offset - 4], b"data");
        let pcm = &mut cue[data_offset..];
        pcm.fill(0);
        for sample in 0..512 {
            let pos = (source_start + sample) * 33;
            let pulse =
                (3_100_000.0 * (std::f64::consts::TAU * sample as f64 / 48.0).sin()).round() as i32;
            pcm[pos..pos + 3].copy_from_slice(&pulse.to_le_bytes()[..3]);
        }
        fs::write(path.join("input.wav"), cue).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .arg("encode")
            .arg("--job-xml")
            .arg(&job)
            .env("JOCFORGE_CACHE_DIR", path.join("cache"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let ec3 = fs::read(path.join(output)).unwrap();
        assert_eq!(&ec3[..2], &[0x0b, 0x77]);
        ((ec3[5] & 7) << 2) | (ec3[6] >> 6)
    };
    let early = dialnorm(32, 0);
    let late = dialnorm(32, 1024);
    assert!(late < 31, "terminal tone was measured as silence");
    assert_eq!(early, late);
    // The extra millisecond is programme silence; the rest of its callback is not.
    assert_eq!(dialnorm(33, 1024), late);
    // Adding an equal duration of digital silence halves the mean energy.
    assert_eq!(dialnorm(64, 1024), late + 3);
}

#[test]
fn explicitly_unused_adm_tracks_preserve_the_bitstream() {
    fn chunk(out: &mut Vec<u8>, name: &[u8], payload: &[u8]) {
        out.extend_from_slice(name);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 != 0 {
            out.push(0);
        }
    }

    fn spread(cue: &[u8], channels: u16, active_slots: &[u16; 11], mark_unused: bool) -> Vec<u8> {
        let mut wave = cue[..12].to_vec();
        let mut chunks = &cue[12..];
        while !chunks.is_empty() {
            let size = u32::from_le_bytes(chunks[4..8].try_into().unwrap()) as usize;
            let name = &chunks[..4];
            let payload = &chunks[8..8 + size];
            let mut updated = payload.to_vec();
            match name {
                b"fmt " => {
                    updated[2..4].copy_from_slice(&channels.to_le_bytes());
                    updated[4..8].copy_from_slice(&48_000_u32.to_le_bytes());
                    updated[8..12].copy_from_slice(&(144_000 * u32::from(channels)).to_le_bytes());
                    updated[12..14].copy_from_slice(&(3 * channels).to_le_bytes());
                }
                b"chna" => {
                    for (entry, slot) in updated[4..].chunks_exact_mut(40).zip(active_slots) {
                        entry[..2].copy_from_slice(&slot.to_le_bytes());
                    }
                    if mark_unused {
                        updated[..2].copy_from_slice(&channels.to_le_bytes());
                        updated[2..4].copy_from_slice(&channels.to_le_bytes());
                        for slot in (1..=channels).filter(|slot| !active_slots.contains(slot)) {
                            updated.extend_from_slice(&slot.to_le_bytes());
                            updated
                                .extend_from_slice(format!("ATU_{:08X}", 4096 + slot).as_bytes());
                            updated.extend_from_slice(b"AT_00000000_00AP_00000000\0");
                        }
                    }
                }
                b"dbmd" => {
                    // The stock fixture has one dialogue section then the PCM
                    // track table. Give the object track and unused lane
                    // different flags so projecting by compact index is wrong.
                    const TABLE: usize = 4 + 3 + 248 + 1;
                    assert_eq!(updated[TABLE], 10);
                    let size = 142 + 2 * channels;
                    updated[TABLE + 1..TABLE + 3].copy_from_slice(&size.to_le_bytes());
                    let start = TABLE + 3;
                    updated.resize(start + usize::from(size) + 2, 0);
                    updated[start + 4..start + 6].copy_from_slice(&channels.to_le_bytes());
                    let rows = start + 142;
                    updated[rows..].fill(0);
                    for slot in 1..=channels {
                        let i = usize::from(slot - 1);
                        if slot == active_slots[10] {
                            updated[rows + i] = 1;
                        } else if !active_slots.contains(&slot) {
                            updated[rows + usize::from(channels) + i] = 2;
                        }
                    }
                    let check = start + usize::from(size);
                    updated[check] = updated[start..check]
                        .iter()
                        .copied()
                        .fold(size.to_le_bytes()[0], u8::wrapping_add)
                        .wrapping_neg();
                    updated[check + 1] = 0;
                }
                b"data" => {
                    updated.clear();
                    for frame in payload.chunks_exact(33) {
                        for slot in 1..=channels {
                            let sample = active_slots
                                .iter()
                                .position(|n| *n == slot)
                                .map_or(&[0, 0, 16][..], |i| &frame[i * 3..][..3]);
                            updated.extend_from_slice(sample);
                        }
                    }
                }
                _ => {}
            }
            chunk(&mut wave, name, &updated);
            chunks = &chunks[8 + size + size % 2..];
        }
        let riff_size = (wave.len() - 8) as u32;
        wave[4..8].copy_from_slice(&riff_size.to_le_bytes());
        wave
    }

    let encode = |cue: &[u8]| {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("cue.wav");
        let output = dir.path().join("cue.ec3");
        fs::write(&input, cue).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .arg("encode")
            .arg(input)
            .arg(&output)
            .args(["--data-rate", "384"])
            .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        if run.status.success() {
            Ok(fs::read(output).unwrap())
        } else {
            assert!(!output.exists());
            Err(String::from_utf8_lossy(&run.stderr).into_owned())
        }
    };

    let cue = synthetic_adm::synthetic_cue_with_extensible_fmt(96, true);
    let baseline = encode(&spread(
        &cue,
        11,
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        true,
    ))
    .unwrap();
    assert_eq!(baseline.len(), 4608);
    for (channels, slots) in [
        (12, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
        (12, [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
        (55, [1, 4, 7, 10, 13, 16, 19, 22, 25, 32, 55]),
    ] {
        assert_eq!(
            encode(&spread(&cue, channels, &slots, true)).unwrap(),
            baseline
        );
        assert!(encode(&spread(&cue, channels, &slots, false)).is_err());
    }
}

#[test]
fn compact_beds_match_explicit_silent_channels() {
    let full = ["L", "R", "C", "LFE", "Ls", "Rs", "Lrs", "Rrs", "Ltm", "Rtm"];
    for bed in [
        &["C"][..],
        &full[..2],
        &["L", "R", "C", "Ls", "Rs"],
        &full[..6],
        &full[..8],
        &["Rtm", "Ls", "L", "C", "LFE", "Rs", "Ltm", "R"],
    ] {
        let encode =
            |labels: &[&str]| encode_bed_cue(synthetic_adm::cue_with_bed(3072, false, labels, bed));
        let compact = encode(bed);
        assert_eq!(compact.len(), 3072);
        assert!(compact == encode(&full), "{bed:?}");
    }
}

fn encode_bed_cue(wave: Vec<u8>) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cue.wav");
    let output = dir.path().join("cue.ec3");
    fs::write(&input, wave).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_jocforge"))
        .arg("encode")
        .arg(input)
        .arg(&output)
        .args(["--data-rate", "384"])
        .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    fs::read(output).unwrap()
}

#[test]
fn extended_beds_match_explicit_fixed_objects() {
    let full = ["L", "R", "C", "LFE", "Ls", "Rs", "Lrs", "Rrs", "Ltm", "Rtm"];
    let fixed = [
        ("Lw", [0, 5285, 0]),
        ("Rw", [32767, 5285, 0]),
        ("Ltf", [0, 0, 32767]),
        ("Rtf", [32767, 0, 32767]),
        ("Ltr", [0, 32767, 32767]),
        ("Rtr", [32767, 32767, 32767]),
    ];
    for (base, extra) in [(&full[..8], &fixed[2..]), (&full[..], &fixed[..])] {
        let mut bed = base.to_vec();
        bed.extend(extra.iter().rev().map(|(name, _)| *name));
        let actual = encode_bed_cue(synthetic_adm::cue_with_bed(3072, false, &bed, &bed));
        let reference = encode_bed_cue(synthetic_adm::cue_with_fixed_objects(
            3072, false, &full, &bed, extra,
        ));
        assert_eq!(actual.len(), 3072);
        assert!(actual == reference, "{bed:?}");
    }
}

#[test]
fn separate_flat7x_rates_preserve_cold_and_cached_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cue.wav");
    fs::write(
        &input,
        synthetic_adm::synthetic_cue_samples_with_format(8193, false),
    )
    .unwrap();
    let encode = |name: &str, core: &str, surround: &str, hit: bool| {
        let folder = dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        let output = folder.join("cue.candidate.ec3");
        let result = Command::new(env!("CARGO_BIN_EXE_jocforge"))
            .arg("encode")
            .arg(&input)
            .arg(&output)
            .args([
                "--joc-layout",
                "flat7x",
                "--core-rate",
                core,
                "--surround-rate",
                surround,
            ])
            .env("JOCFORGE_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success(), "{log}");
        assert_eq!(log.contains("Loudness cache hit"), hit, "{log}");
        fs::read(output).unwrap()
    };
    let cold = encode("cold", "640", "384", false);
    assert!(!cold.is_empty());
    assert_eq!(cold, encode("warm", "640", "384", true));
    let swapped = encode("swapped", "384", "640", true);
    assert_eq!(swapped.len(), cold.len());
    assert_eq!(&cold[2560..2562], &[0x0b, 0x77]);
    assert_eq!(&swapped[1536..1538], &[0x0b, 0x77]);
}

#[test]
fn expected_input_digest_verifies_cold_and_cached_encodes() {
    use jocforge_io::pcm::riff_pcm24::{FileRiffDataReader, RiffDataReader};

    let bed = ["L", "R", "C", "LFE", "Ls", "Rs", "Lrs", "Rrs", "Ltm", "Rtm"];
    let active = [
        "L", "R", "C", "LFE", "Ls", "Rs", "Lrs", "Rrs", "Ltm", "Rtm", "TopL", "TopR", "RearL",
        "RearR",
    ];
    let fixed = [
        ("TopL", [0, 0, 32767]),
        ("TopR", [32767, 0, 32767]),
        ("RearL", [0, 32767, 32767]),
        ("RearR", [32767, 32767, 32767]),
    ];
    let mut wave = synthetic_adm::cue_with_fixed_objects(8193, false, &bed, &active, &fixed);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cue.adm.wav");
    fs::write(&input, &wave).unwrap();
    let digest = FileRiffDataReader::open(&input).unwrap().sha256().unwrap();
    let mut expected = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        write!(expected, "{byte:02x}").unwrap();
    }
    let encode = |name: &str, cache: &str, verify: bool, hit: bool, success: bool| {
        let attempt = dir.path().join(name);
        fs::create_dir(&attempt).unwrap();
        let output = attempt.join("cue.candidate.ec3");
        let mut command = Command::new(env!("CARGO_BIN_EXE_jocforge"));
        command
            .arg("encode")
            .arg(&input)
            .arg(&output)
            .args(["--joc-layout", "flat7x", "--total-rate", "1024"])
            .env("JOCFORGE_CACHE_DIR", dir.path().join(cache));
        if verify {
            command.arg("--expected-input-sha256").arg(&expected);
        }
        let run = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.success(), success, "{name}: {stderr}");
        assert_eq!(
            stderr.contains("Loudness cache hit"),
            hit,
            "{name}: {stderr}"
        );
        assert_eq!(output.exists(), success, "{name}: {stderr}");
        if !success {
            assert!(
                stderr.contains("SOURCE_SHA256_MISMATCH"),
                "{name}: {stderr}"
            );
        }
        success.then(|| fs::read(output).unwrap())
    };
    let reference = encode("default", "reference", false, false, true);
    assert_eq!(encode("cold", "cache", true, false, true), reference);
    assert_eq!(encode("warm", "cache", true, true, true), reference);

    // Keep the claimed identity and layout, but change the bytes behind the cache key.
    *wave.last_mut().unwrap() ^= 1;
    fs::write(&input, wave).unwrap();
    encode("bad-cold", "empty", true, false, false);
    encode("bad-warm", "cache", true, true, false);
}
