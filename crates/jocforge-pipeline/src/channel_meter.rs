// pattern: Imperative Shell
//! Loads the authenticated gain, filter and window inputs for offline fixed-scene metering.

use jocforge_application::{
    ProgrammeId,
    meter_finalization_bridge::{FixedLayoutMeter, PreparedJobInputIdentity},
    output_publication::AttemptId,
};
use jocforge_io::provider::{
    SelectedSpatialColdProviderRoots, load_meter_direct_provider_inventory,
    load_selected_spatial_cold_provider_candidate_for_selected_profile,
};
use std::sync::Arc;

/// Opens the fixed-channel loudness prepass for one admitted source.
pub fn fixed_layout_meter(
    programme: ProgrammeId,
    attempt: AttemptId,
    identity: Arc<PreparedJobInputIdentity>,
) -> Result<FixedLayoutMeter, String> {
    let assets = crate::meter_prepass::unpack_provider_supplements().map_err(|e| e.to_string())?;
    let tree = assets.tree();
    let direct =
        load_meter_direct_provider_inventory(tree.child("METER-APPROVED-PARAMETER-ASSETS-V1"))
            .map_err(|e| format!("PCM meter parameters: {e:?}"))?;
    let spatial = load_selected_spatial_cold_provider_candidate_for_selected_profile(
        SelectedSpatialColdProviderRoots::new(
            tree.child("ADM-F03W-APPROVED-PROVIDER-BUNDLE-V1"),
            tree.child("F01B-F03W-COLD-STATE-ASSETS-V1"),
        ),
    )
    .map_err(|e| format!("PCM meter window: {e:?}"))?;
    FixedLayoutMeter::new(programme, attempt, identity, &direct, spatial.window_q15())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jocforge_domain::{
        frontend::{
            channel_scene::{ChannelLayout, ChannelScene, SpeakerRole},
            job_configuration::SelectedDrcProfile,
            pcm_format::{PcmContainer, PcmSampleFormat},
        },
        meter::{
            channel_meter::FixedLayoutMeasurement,
            prepared_job_identity::{PreparedInputResourceIdentity, PreparedPcmProvenance},
        },
    };
    use sha2::{Digest, Sha256};

    fn measure(
        layout: ChannelLayout,
        order: &[SpeakerRole],
        channels: &[(SpeakerRole, f32)],
        active_frames: std::ops::Range<usize>,
        chunk_frames: usize,
    ) -> FixedLayoutMeasurement {
        let frames = active_frames.end;
        let mut pcm = Vec::with_capacity(frames * order.len());
        let mut hash = Sha256::new();
        for frame in 0..frames {
            for speaker in order {
                let gain = channels
                    .iter()
                    .find(|(role, _)| role == speaker && active_frames.contains(&frame))
                    .map_or(0.0, |(_, gain)| *gain);
                let sample = gain * (std::f32::consts::TAU * (frame % 48) as f32 / 48.0).sin();
                pcm.push(sample);
                hash.update(sample.to_le_bytes());
            }
        }
        let source = PreparedPcmProvenance::new(
            ChannelScene::new(layout, order).unwrap(),
            PcmContainer::Raw,
            PcmSampleFormat::F32Le,
            32,
            frames as u64,
        )
        .unwrap();
        let identity = Arc::new(
            PreparedJobInputIdentity::for_pcm(
                PreparedInputResourceIdentity::new(hash.finalize().into(), (pcm.len() * 4) as u64),
                source,
                SelectedDrcProfile::None,
                SelectedDrcProfile::None,
            )
            .unwrap(),
        );
        let mut meter = fixed_layout_meter(
            ProgrammeId::new("fixed-channel-meter-test").unwrap(),
            AttemptId::new(1),
            identity.clone(),
        )
        .unwrap();
        assert!(meter.push_interleaved(&[f32::NAN]).is_err());
        for chunk in pcm.chunks(chunk_frames * order.len()) {
            meter.push_interleaved(chunk).unwrap();
        }
        let measured = meter.finish().unwrap();
        assert_eq!(measured.source_frames(), frames as u64);
        assert_eq!(
            measured.dependents().receipt().input_sha256(),
            &identity.resource().input_sha256()
        );
        assert_eq!(
            measured.dependents().receipt().meter_terminal_sha256(),
            measured.meter_reference().state_sha256()
        );
        measured
    }

    #[test]
    fn fixed_scene_meter_measures_audio_and_preserves_physical_permutations() {
        use SpeakerRole::{TopFrontLeft, WideRight};
        let layout = ChannelLayout::NineOneSix;
        let canonical = layout.speakers();
        let mut reversed = canonical.to_vec();
        reversed.reverse();
        let frames = 24_577;
        let active = [(WideRight, 0.07), (TopFrontLeft, 0.04)];
        let a = measure(layout, canonical, &active, 0..frames, 1536);
        let b = measure(layout, &reversed, &active, 0..frames, 192);
        assert!(a.absolute_gate_blocks() > 0);
        let a = a.dependents().receipt();
        let b = b.dependents().receipt();
        assert_ne!(a.config_sha256(), b.config_sha256());
        assert_eq!(a.selected_lufs_word(), b.selected_lufs_word());
        let level = f32::from_bits(a.selected_lufs_word());
        assert!((-40.0..-10.0).contains(&level), "level = {level}");
        let lower = measure(
            layout,
            canonical,
            &[(WideRight, 0.035), (TopFrontLeft, 0.02)],
            0..frames,
            1024,
        );
        let quiet = f32::from_bits(lower.dependents().receipt().selected_lufs_word());
        assert!(
            (level - quiet - 6.02).abs() < 0.5,
            "level = {level}, half-amplitude level = {quiet}"
        );
    }

    #[test]
    fn lfe_contributes_to_peak_and_is_excluded_from_loudness() {
        let layout = ChannelLayout::FiveOne;
        let lfe = measure(
            layout,
            layout.speakers(),
            &[(SpeakerRole::Lfe, 0.1)],
            0..8193,
            79,
        );
        let silence = measure(layout, layout.speakers(), &[], 0..8193, 256);
        assert_eq!(lfe.absolute_gate_blocks(), 0);
        let a = lfe.dependents().receipt();
        let b = silence.dependents().receipt();
        assert_eq!(a.selected_lufs_word(), b.selected_lufs_word());
        assert!(f32::from_bits(a.true_peak_word()) > f32::from_bits(b.true_peak_word()));
    }

    #[test]
    fn audio_in_the_last_partial_meter_block_reaches_the_true_peak_owner() {
        let layout = ChannelLayout::FiveOne;
        for frames in [1535, 10561] {
            let measured = measure(
                layout,
                layout.speakers(),
                &[(SpeakerRole::FrontLeft, 0.15)],
                frames - 400..frames,
                123,
            );
            let receipt = measured.dependents().receipt();
            assert!(
                f32::from_bits(receipt.true_peak_word()) > -30.0,
                "frames={frames}"
            );
            assert!(receipt.energy_windows() * 960 >= frames as u64);
        }
    }
}
