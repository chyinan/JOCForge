// pattern: Imperative Shell
#![cfg(not(target_arch = "wasm32"))]

use jocforge_pipeline::pcm_stream::{
    ChannelLayout, CodecRateProfile, EncodedAccessUnit, JocReconstructionLayout, PcmEncoderSession,
    PcmStreamConfig, PullResult, SelectedDrcProfile,
};

fn config() -> PcmStreamConfig {
    PcmStreamConfig {
        channel_layout: ChannelLayout::FiveOne,
        channel_order: None,
        sample_rate: 48_000,
        joc_layout: JocReconstructionLayout::ExistingSelectedFivePointOne,
        codec_rate: CodecRateProfile::Kbps1024,
        dialnorm: -24,
        line_drc: SelectedDrcProfile::None,
        rf_drc: SelectedDrcProfile::None,
    }
}

fn tail(session: &mut PcmEncoderSession) -> Vec<EncodedAccessUnit> {
    session.finish().unwrap();
    assert!(session.finish().is_err());
    let mut result = Vec::new();
    loop {
        match session.pull().unwrap() {
            PullResult::AccessUnit(unit) => result.push(unit),
            PullResult::Finished => return result,
            PullResult::NeedInput => panic!("finished input requested more samples"),
        }
    }
}

#[test]
fn bounds_backpressure_delivers_before_eof_and_preserves_every_valid_sample() {
    assert_stream_is_fragmentation_independent(config(), 4096);
}

#[test]
fn height_pair_packets_remain_complete_and_identical_across_fragmentation_and_seek() {
    let config = PcmStreamConfig {
        channel_layout: ChannelLayout::SevenOneFour,
        joc_layout: JocReconstructionLayout::HeightPairWithPhase,
        ..config()
    };
    assert_stream_is_fragmentation_independent(config, 6656);
}

fn assert_stream_is_fragmentation_independent(config: PcmStreamConfig, au_bytes: usize) {
    const FRAMES: usize = 1536 * 8 + 1535;
    let channels = config.channel_layout.speakers().len();
    let paired = config.joc_layout.uses_seven_carriers();
    let samples: Vec<f32> = (0..FRAMES * channels)
        .map(|i| (i % 1789) as f32 / 2000.0 - 0.4)
        .collect();
    let mut session = PcmEncoderSession::new(config).unwrap();
    assert!(matches!(session.pull().unwrap(), PullResult::NeedInput));
    let mut consumed = session.push_interleaved(&samples).unwrap();
    assert!(consumed > 0 && consumed < FRAMES);
    assert_eq!(session.queued_aus(), 2);
    let latency = session.latency();
    assert_eq!(latency.first_au_produced_at_frames, Some(7680));
    assert_eq!(latency.first_au_pulled_at_frames, None);
    assert_eq!(latency.first_au_produced_after_finish, Some(false));
    assert_eq!(latency.last_live_lookahead_frames, Some(6400));
    assert_eq!(
        session
            .push_interleaved(&samples[consumed * channels..])
            .unwrap(),
        0
    );
    let mut packets = Vec::new();
    while consumed < FRAMES {
        if let PullResult::AccessUnit(unit) = session.pull().unwrap() {
            packets.push(unit);
        } else {
            panic!("backpressured input must have a complete packet ready");
        }
        consumed += session
            .push_interleaved(&samples[consumed * channels..])
            .unwrap();
    }
    packets.extend(tail(&mut session));
    assert_eq!(packets.len(), (FRAMES + 256).div_ceil(1536));
    let mut next_sample = 0;
    for (index, packet) in packets.iter().enumerate() {
        assert_eq!(packet.pts_samples, next_sample);
        assert_eq!(packet.skip_samples, if index == 0 { 256 } else { 0 });
        assert_eq!(packet.epoch, 0);
        assert_eq!(packet.bytes.len(), au_bytes);
        assert_eq!(&packet.bytes[..2], [0x0b, 0x77]);
        if paired {
            assert_eq!(&packet.bytes[2560..2562], [0x0b, 0x77]);
            assert_eq!(
                packet.bytes[2562] >> 6,
                1,
                "dependent syncframe follows the 640 kbps core"
            );
        }
        next_sample += u64::from(packet.valid_samples);
    }
    assert_eq!(next_sample, FRAMES as u64);

    // Change storage, chunk boundaries, pull timing and the epoch origin.
    session.seek(48_000).unwrap();
    assert_eq!(session.latency().first_au_produced_at_frames, None);
    let planes: Vec<Vec<_>> = (0..channels)
        .map(|c| samples[c..].iter().step_by(channels).copied().collect())
        .collect();
    let mut other = Vec::new();
    let mut position = 0;
    while position < FRAMES {
        let end = FRAMES.min(position + 191);
        let block: Vec<_> = planes.iter().map(|plane| &plane[position..end]).collect();
        position += session.push_planar(&block).unwrap();
        while let PullResult::AccessUnit(unit) = session.pull().unwrap() {
            other.push(unit);
        }
    }
    other.extend(tail(&mut session));
    assert_eq!(packets.len(), other.len());
    for (a, b) in packets.iter().zip(other) {
        assert_eq!(a.bytes, b.bytes);
        assert_eq!(a.pts_samples + 48_000, b.pts_samples);
        assert_eq!(a.valid_samples, b.valid_samples);
        assert_eq!(b.epoch, 1);
    }
    session.reset().unwrap();
    session.push_interleaved(&samples).unwrap();
    assert!(matches!(session.pull().unwrap(), PullResult::AccessUnit(_)));
    let error = session
        .push_interleaved(&vec![f32::INFINITY; channels])
        .unwrap_err();
    assert_eq!(error.delivered_aus, 1);
    assert_eq!(session.queued_aus(), 0);
    assert_eq!(session.pull().unwrap_err().delivered_aus, 1);
}

#[test]
fn invalid_input_cancellation_and_empty_finish_are_explicit_terminal_states() {
    let mut invalid = config();
    invalid.dialnorm = 0;
    assert!(PcmEncoderSession::new(invalid).is_err());
    let mut session = PcmEncoderSession::new(config()).unwrap();
    assert_eq!(session.push_interleaved(&[0.0; 6]).unwrap(), 1);
    let error = session.push_planar(&[&[0.0; 2], &[0.0]]).unwrap_err();
    assert_eq!(error.delivered_aus, 0);
    assert!(session.pull().is_err());
    session.reset().unwrap();
    let mut block = [0.0; 6];
    block[1] = f32::NAN;
    assert!(session.push_interleaved(&block).is_err());
    session.reset().unwrap();
    session.cancel();
    assert!(session.pull().is_err());
    session.reset().unwrap();
    assert!(tail(&mut session).is_empty());
    assert!(session.push_interleaved(&[0.0; 6]).is_err());
}

#[test]
fn flat7x_streaming_requires_explicit_experimental_admission() {
    let flat = PcmStreamConfig {
        joc_layout: JocReconstructionLayout::Flat7x,
        ..config()
    };
    assert!(PcmEncoderSession::new(flat.clone()).is_err());
    assert!(PcmEncoderSession::new_experimental_flat7x(config()).is_err());
    let mut session = PcmEncoderSession::new_experimental_flat7x(flat).unwrap();
    let samples = [0.2; 6];
    assert_eq!(session.push_interleaved(&samples).unwrap(), 1);
    let output = tail(&mut session);
    assert_eq!(output.len(), 1);
    assert_eq!(output[0].valid_samples, 1);
    assert_eq!(output[0].bytes.len(), 6656);
    session.reset().unwrap();
    assert!(tail(&mut session).is_empty());
}

#[test]
fn eof_drains_through_the_last_real_sample_across_core_alignment_boundaries() {
    let mut session = PcmEncoderSession::new(config()).unwrap();
    for frames in [1, 1280, 1281, 1535, 1536, 1537] {
        let mut samples = vec![0.0; frames * 6];
        samples[(frames - 1) * 6] = 0.25;
        assert_eq!(session.push_interleaved(&samples).unwrap(), frames);
        let units = tail(&mut session);
        assert_eq!(units.len(), (frames + 256).div_ceil(1536));
        assert_eq!(
            units
                .iter()
                .map(|unit| unit.valid_samples as usize)
                .sum::<usize>(),
            frames
        );
        assert_eq!(session.latency().first_au_produced_after_finish, Some(true));
        session.reset().unwrap();
    }
}
