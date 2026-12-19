// pattern: Imperative Shell
//! Original synthetic ADM shared by the CLI and WASM integration tests.
use std::fmt::Write;

fn chunk(dst: &mut Vec<u8>, name: [u8; 4], payload: &[u8]) {
    dst.extend(name);
    dst.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    dst.extend(payload);
    if payload.len() % 2 == 1 {
        dst.push(0);
    }
}

/// Generates the team's original 11-track test cue, up to 999 ms at 48 kHz.
pub fn synthetic_cue(duration_ms: usize) -> Vec<u8> {
    synthetic_cue_with_extensible_fmt(duration_ms, false)
}

pub fn synthetic_cue_with_extensible_fmt(duration_ms: usize, extensible: bool) -> Vec<u8> {
    synthetic_cue_samples_with_format(duration_ms * 48, extensible)
}

pub fn synthetic_cue_samples_with_format(samples: usize, extensible: bool) -> Vec<u8> {
    cue_with_bed(
        samples,
        extensible,
        &["L", "R", "C", "LFE", "Ls", "Rs", "Lrs", "Rrs", "Ltm", "Rtm"],
        &[],
    )
}

pub fn cue_with_bed(samples: usize, extensible: bool, bed: &[&str], active: &[&str]) -> Vec<u8> {
    cue_with_fixed_objects(samples, extensible, bed, active, &[])
}

pub fn cue_with_fixed_objects(
    samples: usize,
    extensible: bool,
    bed: &[&str],
    active: &[&str],
    fixed: &[(&str, [i32; 3])],
) -> Vec<u8> {
    assert!(samples < 60 * 48_000);
    let units = (samples * 25 + 6) / 12;
    let duration = format!("00:00:{:02}.{:05}", units / 100_000, units % 100_000);
    let mut formats = String::new();
    let count = u16::try_from(bed.len() + 1 + fixed.len()).unwrap();
    let stride = count * 3;
    let mut chna = [count.to_le_bytes(); 2].concat();
    let mut refs = String::new();
    let mut groups = vec![(1, bed, None), (3, &["Cue"][..], None)];
    for (name, xyz) in fixed {
        groups.push((3, std::slice::from_ref(name), Some(*xyz)));
    }
    for (index, (kind, labels, xyz)) in groups.into_iter().enumerate() {
        let typ = if kind == 1 {
            "DirectSpeakers"
        } else {
            "Objects"
        };
        let obj = if kind == 1 {
            "AO_1001".to_owned()
        } else {
            format!("AO_{:04X}", 0x100A + index)
        };
        write!(refs, "<audioObjectIDRef>{obj}</audioObjectIDRef>").unwrap();
        let pack = format!("AP_{kind:04X}{:04X}", 0x1000 + index.max(1));
        let mut tracks = String::new();
        let mut channels = String::new();
        for (j, label) in labels.iter().enumerate() {
            let i = if kind == 1 {
                u16::try_from(j + 1).unwrap()
            } else {
                u16::try_from(bed.len() + index).unwrap()
            };
            let uid = format!("ATU_{i:08X}");
            let id = format!("{kind:04X}{:04X}", 4097 + j + index.saturating_sub(1));
            let (track, stream, channel) = (
                format!("AT_{id}_01"),
                format!("AS_{id}"),
                format!("AC_{id}"),
            );
            write!(tracks, "<audioTrackUIDRef>{uid}</audioTrackUIDRef>").unwrap();
            write!(
                channels,
                "<audioChannelFormatIDRef>{channel}</audioChannelFormatIDRef>"
            )
            .unwrap();
            let position = if kind == 1 {
                format!("<speakerLabel>RC_{label}</speakerLabel>")
            } else {
                "<jumpPosition interpolationLength=\"0\">1</jumpPosition>".into()
            };
            let [x, y, z] = xyz
                .map(|[x, y, z]| {
                    [
                        f64::from(x) / 16384. - 1.,
                        1. - f64::from(y) / 16384.,
                        f64::from(z) / 32768.,
                    ]
                })
                .unwrap_or([0., 1., 0.]);
            write!(formats, r#"
              <audioChannelFormat audioChannelFormatID="{channel}" audioChannelFormatName="{label}" typeDefinition="{typ}" typeLabel="{kind:04X}">
                <audioBlockFormat audioBlockFormatID="AB_{id}_00000001" rtime="00:00:00.00000" duration="{duration}">
                    <cartesian>1</cartesian><position coordinate="X">{x}</position><position coordinate="Y">{y}</position><position coordinate="Z">{z}</position>{position}
                </audioBlockFormat>
              </audioChannelFormat>
              <audioStreamFormat audioStreamFormatID="{stream}" audioStreamFormatName="{label}" formatLabel="0001" formatDefinition="PCM"><audioChannelFormatIDRef>{channel}</audioChannelFormatIDRef><audioTrackFormatIDRef>{track}</audioTrackFormatIDRef></audioStreamFormat>
              <audioTrackFormat audioTrackFormatID="{track}" audioTrackFormatName="{label}" formatLabel="0001" formatDefinition="PCM"><audioStreamFormatIDRef>{stream}</audioStreamFormatIDRef></audioTrackFormat>
              <audioTrackUID UID="{uid}" sampleRate="48000" bitDepth="24"><audioTrackFormatIDRef>{track}</audioTrackFormatIDRef><audioPackFormatIDRef>{pack}</audioPackFormatIDRef></audioTrackUID>"#).unwrap();
            chna.extend(i.to_le_bytes());
            chna.extend(uid.as_bytes());
            chna.extend(track.as_bytes());
            chna.extend(pack.as_bytes());
            chna.push(0);
        }
        write!(formats,r#"<audioObject audioObjectID="{obj}" audioObjectName="{typ}" start="00:00:00.00000" duration="{duration}"><audioPackFormatIDRef>{pack}</audioPackFormatIDRef>{tracks}</audioObject><audioPackFormat audioPackFormatID="{pack}" audioPackFormatName="{typ}" typeDefinition="{typ}" typeLabel="{kind:04X}">{channels}</audioPackFormat>"#).unwrap();
    }
    let axml = format!(
        r#"<ebuCoreMain xmlns="urn:ebu:metadata-schema:ebuCore_2017"><coreMetadata><format><audioFormatExtended>
        <audioProgramme audioProgrammeID="APR_1001" audioProgrammeName="Cue"><audioContentIDRef>ACO_1001</audioContentIDRef></audioProgramme>
        <audioContent audioContentID="ACO_1001" audioContentName="Cue">{refs}</audioContent>
        {formats}</audioFormatExtended></format></coreMetadata></ebuCoreMain>"#
    );
    let mut dbmd = vec![0; 4];
    let mut tracks = vec![0; 142 + 2 * usize::from(count)];
    tracks[..4].copy_from_slice(&0xf872_6fbdu32.to_le_bytes());
    tracks[4..6].copy_from_slice(&count.to_le_bytes());
    for (id, data) in [(9, vec![0; 248]), (10, tracks)] {
        dbmd.push(id);
        let len = u16::try_from(data.len()).unwrap();
        dbmd.extend(len.to_le_bytes());
        let checksum = data
            .iter()
            .copied()
            .fold(len.to_le_bytes()[0], u8::wrapping_add)
            .wrapping_neg();
        dbmd.extend(data);
        dbmd.push(checksum);
    }
    dbmd.push(0);
    let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
    let tag: u16 = if extensible { 0xfffe } else { 1 };
    let mut fmt = [
        &tag.to_le_bytes()[..],
        &count.to_le_bytes(),
        &48000u32.to_le_bytes(),
        &(48000u32 * u32::from(stride)).to_le_bytes(),
        &stride.to_le_bytes(),
        &24u16.to_le_bytes(),
    ]
    .concat();
    if extensible {
        fmt.extend(22u16.to_le_bytes()); // cbSize
        fmt.extend(24u16.to_le_bytes()); // valid bits
        fmt.extend(0u32.to_le_bytes()); // no speaker mask
        fmt.extend([
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
        ]);
    }
    chunk(&mut wav, *b"fmt ", &fmt);
    chunk(&mut wav, *b"axml", axml.as_bytes());
    chunk(&mut wav, *b"chna", &chna);
    chunk(&mut wav, *b"dbmd", &dbmd);
    let stride = usize::from(stride);
    let mut pcm = vec![0; samples * stride];
    for (i, sample) in pcm.chunks_exact_mut(stride).enumerate() {
        for (channel, label) in bed
            .iter()
            .chain(std::iter::once(&"Cue"))
            .chain(fixed.iter().map(|(name, _)| name))
            .enumerate()
        {
            if let Some(index) = active.iter().position(|item| item == label) {
                sample[channel * 3 + 2] = if i % (17 + index) < 8 { 3 } else { 253 };
            }
        }
        sample[bed.len() * 3 + 2] = if i % 48 < 24 { 8 } else { 248 };
    }
    chunk(&mut wav, *b"data", &pcm);
    let size = u32::try_from(wav.len() - 8).unwrap();
    wav[4..8].copy_from_slice(&size.to_le_bytes());
    wav
}
