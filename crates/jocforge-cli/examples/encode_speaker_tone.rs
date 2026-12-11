// pattern: Imperative Shell
//! Encodes a 7.1.4 mix, supplying interleaved samples to the public push/pull API.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use jocforge::pcm_stream::{
        ChannelLayout, CodecRateProfile, JocReconstructionLayout, PcmEncoderSession,
        PcmStreamConfig, PullResult, SelectedDrcProfile,
    };
    use std::{fs::OpenOptions, io::Write};

    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: encode_speaker_tone NEW_OUTPUT.ec3")?;
    let mut session = PcmEncoderSession::new(PcmStreamConfig {
        channel_layout: ChannelLayout::SevenOneFour,
        channel_order: None,
        sample_rate: 48_000,
        joc_layout: JocReconstructionLayout::ExistingSelectedFivePointOne,
        codec_rate: CodecRateProfile::Kbps1024,
        dialnorm: -24,
        line_drc: SelectedDrcProfile::None,
        rf_drc: SelectedDrcProfile::None,
    })?;
    let mut output = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut pcm = [0.0; 256 * 12];
    let mut position = 0;
    while position < 8193 {
        let frames = (8193 - position).min(256);
        for (i, frame) in pcm.chunks_exact_mut(12).take(frames).enumerate() {
            frame[0] = if (position + i) % 100 < 50 {
                0.125
            } else {
                -0.125
            };
        }
        position += session.push_interleaved(&pcm[..frames * 12])?;
        while let PullResult::AccessUnit(au) = session.pull()? {
            output.write_all(&au.bytes)?;
        }
    }
    session.finish()?;
    loop {
        match session.pull()? {
            PullResult::AccessUnit(au) => output.write_all(&au.bytes)?,
            PullResult::Finished => break,
            PullResult::NeedInput => return Err("encoder needs input after finish".into()),
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
