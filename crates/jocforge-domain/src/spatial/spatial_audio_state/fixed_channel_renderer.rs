// pattern: Functional Core
//! Fixed PCM roles feed the same OAMD reader, bed downmix, QMF and fit as the spatial pipeline.

use std::{collections::VecDeque, fmt, sync::Arc};

use super::{
    SelectedJocQmfProjection, SpatialAudioAfterProposal, SpatialAudioError,
    SpatialAudioJoinMetadata, SpatialAudioMachine, SpatialAudioState,
    spatial_audio_composer::{InitialTargetGains, ReaderAttemptBinding, project_receiver_rows},
};
use crate::{
    frontend::{
        channel_scene::ChannelScene,
        job_configuration::{MainTargetTrim, SurroundHeightTrim},
    },
    joc::{
        JocObjectCount,
        oamd::reader_target::{
            ReaderTargetState, ReaderTargetUpdateReceipt, stage_fixed_channel_targets,
        },
    },
    numeric::FiniteF32,
    profile::EncodingProfile,
    spatial::{
        post_window_fanout::CallbackPhase,
        production_callback::selected_audio_provider_bundle::SelectedSpatialAudioProviderBundle,
    },
    timeline::FrontendCallbackIndex,
    transaction::{CallbackLineageIdentity, CallbackTransactionId},
};

const FRAME_SAMPLES: usize = 1536;
const TYPE10_ROWS: usize = 16;
const DELAY_CALLBACKS: usize = 2;

struct ChannelBlock {
    lineage: CallbackLineageIdentity,
    samples: Box<[f32]>,
}

impl ChannelBlock {
    fn from_pcm(
        target_slots: &[Option<usize>],
        lineage: CallbackLineageIdentity,
        rows: &[Vec<u32>],
    ) -> Result<Self, FixedChannelRenderError> {
        if rows.len() != target_slots.len() || rows.iter().any(|row| row.len() != FRAME_SAMPLES) {
            return Err(FixedChannelRenderError::PcmShape);
        }
        let mut samples = vec![0.0; TYPE10_ROWS * FRAME_SAMPLES];
        for (target, row) in target_slots.iter().zip(rows) {
            let row_index = target.map_or(0, |slot| slot + 1);
            let start = row_index * FRAME_SAMPLES;
            for (dest, bits) in samples[start..start + FRAME_SAMPLES].iter_mut().zip(row) {
                *dest = f32::from_bits(*bits);
                if !dest.is_finite() || !(-1.0..=1.0).contains(dest) {
                    return Err(FixedChannelRenderError::PcmSample);
                }
            }
        }
        Ok(Self {
            lineage,
            samples: samples.into_boxed_slice(),
        })
    }
}

/// One complete spatial source, including the targets that determined the coded downmix.
pub struct FixedChannelFrame {
    projection: SelectedJocQmfProjection,
    reader: ReaderTargetUpdateReceipt,
}

impl FixedChannelFrame {
    pub const fn projection(&self) -> &SelectedJocQmfProjection {
        &self.projection
    }
    pub const fn reader_receipt(&self) -> &ReaderTargetUpdateReceipt {
        &self.reader
    }
    pub fn final_six(&self) -> &[Box<[FiniteF32]>; 6] {
        self.projection.final_six()
    }
}

/// The source axis of a file is bound to its whole resource. A live axis is bound to
/// the epoch declaration and samples accepted for that callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FixedChannelInputIdentity {
    OfflineResource([u8; 32]),
    StreamEpoch {
        declaration_sha256: [u8; 32],
        epoch: u64,
    },
}

impl From<[u8; 32]> for FixedChannelInputIdentity {
    fn from(digest: [u8; 32]) -> Self {
        Self::OfflineResource(digest)
    }
}

impl FixedChannelInputIdentity {
    fn source_axis_digest(self, input: &ChannelBlock, phase: CallbackPhase) -> [u8; 32] {
        match self {
            Self::OfflineResource(digest) => digest,
            Self::StreamEpoch {
                declaration_sha256,
                epoch,
            } => {
                use sha2::{Digest, Sha256};
                let mut hash = Sha256::new();
                hash.update(b"jocforge.live-pcm.callback.v1\0");
                hash.update(declaration_sha256);
                hash.update(epoch.to_le_bytes());
                hash.update(input.lineage.callback_index().value().to_le_bytes());
                hash.update([match phase {
                    CallbackPhase::Normal => 0,
                    CallbackPhase::CachedDrain => 1,
                    CallbackPhase::FreshZeroInputDrain => 2,
                }]);
                for sample in &input.samples {
                    hash.update(sample.to_le_bytes());
                }
                hash.finalize().into()
            }
        }
    }
}

/// Owns the two-callback input delay, fixed-target reader and receiver for one PCM programme.
pub struct FixedChannelRenderer {
    scene: ChannelScene,
    target_slots: Vec<Option<usize>>,
    source: FixedChannelInputIdentity,
    reader: ReaderTargetState,
    audio: SpatialAudioMachine,
    delay: VecDeque<ChannelBlock>,
}

impl FixedChannelRenderer {
    pub fn new(
        scene: ChannelScene,
        profile: EncodingProfile,
        source: impl Into<FixedChannelInputIdentity>,
        trim: SurroundHeightTrim,
        object_count: JocObjectCount,
        strict_oamd: bool,
    ) -> Result<Self, FixedChannelRenderError> {
        let target_slots = scene
            .coded_target_slots(object_count)
            .map_err(FixedChannelRenderError::Scene)?;
        let audio = SpatialAudioMachine::new_cold(profile)
            .map_err(FixedChannelRenderError::SpatialOwner)?;
        let mut reader = ReaderTargetState::cold();
        reader.object_count = object_count;
        reader.strict_oamd = strict_oamd;
        reader.trim = MainTargetTrim::AfterFold(trim);
        Ok(Self {
            scene,
            target_slots,
            source: source.into(),
            reader,
            audio,
            delay: VecDeque::with_capacity(DELAY_CALLBACKS),
        })
    }

    /// Consumes one complete planar block. The caller provides padded input and zero drain blocks.
    pub fn stage(
        &mut self,
        lineage: CallbackLineageIdentity,
        phase: CallbackPhase,
        pcm_rows: &[Vec<u32>],
        providers: &SelectedSpatialAudioProviderBundle,
    ) -> Result<Option<FixedChannelFrame>, FixedChannelRenderError> {
        let callback = lineage.callback_index();
        if self.audio.committed().callback_index() != callback
            || self.reader.callback_index() != callback
            || self.delay.back().is_some_and(|last| {
                last.lineage.programme_id() != lineage.programme_id()
                    || last.lineage.attempt_id() != lineage.attempt_id()
            })
        {
            return Err(FixedChannelRenderError::CallbackOrder);
        }
        let current = ChannelBlock::from_pcm(&self.target_slots, lineage, pcm_rows)?;
        let lineage = &current.lineage;
        if phase != CallbackPhase::Normal && current.samples.iter().any(|&sample| sample != 0.0) {
            return Err(FixedChannelRenderError::DrainInput);
        }
        let cold;
        let previous = if let Some(block) = self.delay.back() {
            &*block.samples
        } else {
            cold = vec![0.0; TYPE10_ROWS * FRAME_SAMPLES];
            &cold
        };
        let reader = stage_fixed_channel_targets(
            &self.reader,
            &self.scene,
            lineage,
            self.source.source_axis_digest(&current, phase),
            previous,
            &current.samples,
        )
        .map_err(|error| FixedChannelRenderError::Reader(error.code()))?;
        let (reader_after, receipt, _, _) = reader.into_parent_parts();
        let parent = SpatialAudioJoinMetadata::new(
            lineage.programme_id().clone(),
            lineage.attempt_id(),
            lineage.clone(),
            callback,
            self.audio.generation(),
            self.audio.digest(),
            self.audio.profile_identity(),
        );
        let mut root = self.audio.committed.root.clone();
        root.callback_index = FrontendCallbackIndex::new(
            callback
                .value()
                .checked_add(1)
                .ok_or(FixedChannelRenderError::CallbackOrder)?,
        );
        let output = if let Some(receipt) = receipt {
            let delayed = self
                .delay
                .front()
                .ok_or(FixedChannelRenderError::CallbackOrder)?;
            if delayed.lineage.callback_index().value().checked_add(2) != Some(callback.value()) {
                return Err(FixedChannelRenderError::CallbackOrder);
            }
            let attempt = ReaderAttemptBinding::new(lineage.attempt_id(), receipt.attempt_id())
                .map_err(|e| FixedChannelRenderError::Projection(e.code()))?;
            let result = project_receiver_rows(
                &self.audio,
                &parent,
                phase,
                callback,
                delayed.lineage.callback_index(),
                &delayed.samples,
                InitialTargetGains::FixedSpeakerPositions,
                &receipt,
                attempt,
                providers.spatial_audio_joc_providers(),
            )
            .map_err(|e| FixedChannelRenderError::Projection(e.code()))?;
            root.receiver_callback_count = result.projection.receiver_generation_after();
            root.receiver_state = Arc::new(result.receiver_after);
            root.fitting_qmf_state = Arc::new(result.fitting_after);
            Some(FixedChannelFrame {
                projection: result.projection,
                reader: receipt,
            })
        } else {
            if self.delay.len() >= DELAY_CALLBACKS {
                return Err(FixedChannelRenderError::CallbackOrder);
            }
            None
        };
        let state =
            SpatialAudioState::from_root(root).map_err(FixedChannelRenderError::SpatialOwner)?;
        let transaction = CallbackTransactionId::new(&format!(
            "pcm/{}/{}/{}",
            lineage.programme_id().as_str(),
            lineage.attempt_id().value(),
            callback.value()
        ))
        .map_err(|_| FixedChannelRenderError::CallbackOrder)?;
        let replacement = self
            .audio
            .prepare(SpatialAudioAfterProposal::new(state, parent))
            .and_then(|proposal| self.audio.stage(proposal))
            .and_then(|staged| self.audio.replacement_candidate(staged, transaction))
            .map_err(FixedChannelRenderError::SpatialOwner)?;
        self.audio = replacement.into_parts().0;
        self.reader = reader_after;
        if self.delay.len() == DELAY_CALLBACKS {
            self.delay.pop_front();
        }
        self.delay.push_back(current);
        Ok(output)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixedChannelRenderError {
    CallbackOrder,
    PcmShape,
    Scene(crate::frontend::channel_scene::ChannelSceneError),
    PcmSample,
    DrainInput,
    Reader(&'static str),
    Projection(&'static str),
    SpatialOwner(SpatialAudioError),
}

impl fmt::Display for FixedChannelRenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CallbackOrder => {
                f.write_str("fixed-channel callback identity or sequence mismatch")
            }
            Self::Scene(error) => error.fmt(f),
            Self::PcmShape => {
                f.write_str("fixed-channel PCM requires 1536 samples per declared role")
            }
            Self::PcmSample => {
                f.write_str("fixed-channel PCM sample outside the normalized finite range")
            }
            Self::DrainInput => f.write_str("fixed-channel drain requires zero input"),
            Self::Reader(detail) => write!(f, "fixed-channel target reader: {detail}"),
            Self::Projection(detail) => write!(f, "fixed-channel receiver: {detail}"),
            Self::SpatialOwner(detail) => write!(f, "fixed-channel spatial owner: {detail:?}"),
        }
    }
}

impl std::error::Error for FixedChannelRenderError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frontend::channel_scene::{ChannelLayout, SpeakerRole},
        transaction::{AttemptId, ProgrammeId},
    };

    fn lineage() -> CallbackLineageIdentity {
        CallbackLineageIdentity::new(
            ProgrammeId::new("fixed-role-impulses").unwrap(),
            AttemptId::new(1),
            FrontendCallbackIndex::new(0),
        )
    }

    #[test]
    fn live_axis_binds_the_epoch_callback_phase_and_actual_samples() {
        let scene =
            ChannelScene::new(ChannelLayout::FiveOne, ChannelLayout::FiveOne.speakers()).unwrap();
        let mut pcm = vec![vec![0; FRAME_SAMPLES]; scene.order().len()];
        let block = ChannelBlock::from_pcm(
            &scene.coded_target_slots(JocObjectCount::Fifteen).unwrap(),
            lineage(),
            &pcm,
        )
        .unwrap();
        let live = FixedChannelInputIdentity::StreamEpoch {
            declaration_sha256: [3; 32],
            epoch: 4,
        };
        let digest = live.source_axis_digest(&block, CallbackPhase::Normal);
        assert_ne!(digest, [3; 32]);
        assert_ne!(
            digest,
            live.source_axis_digest(&block, CallbackPhase::CachedDrain)
        );
        let next_epoch = FixedChannelInputIdentity::StreamEpoch {
            declaration_sha256: [3; 32],
            epoch: 5,
        };
        assert_ne!(
            digest,
            next_epoch.source_axis_digest(&block, CallbackPhase::Normal)
        );
        pcm[0][1] = 0.25f32.to_bits();
        let changed = ChannelBlock::from_pcm(
            &scene.coded_target_slots(JocObjectCount::Fifteen).unwrap(),
            lineage(),
            &pcm,
        )
        .unwrap();
        assert_ne!(
            digest,
            live.source_axis_digest(&changed, CallbackPhase::Normal)
        );
        let next = CallbackLineageIdentity::new(
            lineage().programme_id().clone(),
            lineage().attempt_id(),
            FrontendCallbackIndex::new(1),
        );
        let next_block = ChannelBlock::from_pcm(
            &scene.coded_target_slots(JocObjectCount::Fifteen).unwrap(),
            next,
            &pcm,
        )
        .unwrap();
        assert_ne!(
            live.source_axis_digest(&changed, CallbackPhase::Normal),
            live.source_axis_digest(&next_block, CallbackPhase::Normal)
        );
        assert_eq!(
            FixedChannelInputIdentity::from([3; 32])
                .source_axis_digest(&next_block, CallbackPhase::Normal),
            [3; 32]
        );
    }

    #[test]
    fn first_receiver_block_starts_at_the_declared_speaker_gains() {
        std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(|| {
            let layout = ChannelLayout::SevenOneFour;
            let scene = ChannelScene::new(layout, layout.speakers()).unwrap();
            let providers = crate::spatial::production_callback::selected_audio_provider_bundle::tests::selected_bundle();
            let mut renderer = FixedChannelRenderer::new(scene, EncodingProfile::selected(), [1; 32], SurroundHeightTrim::UNITY, JocObjectCount::Fifteen, false).unwrap();
            let mut pcm = vec![vec![0; FRAME_SAMPLES]; layout.speakers().len()];
            pcm[2][0] = 0.25f32.to_bits();
            for g in 0..=2 {
                let identity = CallbackLineageIdentity::new(lineage().programme_id().clone(), lineage().attempt_id(), FrontendCallbackIndex::new(g));
                let frame = renderer.stage(identity, CallbackPhase::Normal, &pcm, &providers).unwrap();
                if g == 2 {
                    let frame = frame.unwrap();
                    let gains = frame.reader_receipt().target_words();
                    assert!(gains.iter().any(|&bits| f32::from_bits(bits) > 0.0));
                    for (row, target) in frame.projection().geometry_rows_before().iter().zip(gains.chunks_exact(6)) {
                        assert_eq!(row.current_words(), target);
                    }
                } else {
                    assert!(frame.is_none());
                }
            }
        }).unwrap().join().unwrap();
    }

    #[test]
    fn reversed_physical_impulses_reach_the_exact_target_without_crossfeed() {
        let layout = ChannelLayout::NineOneSix;
        let order = layout.speakers().iter().rev().copied().collect::<Vec<_>>();
        let scene = ChannelScene::new(layout, &order).unwrap();
        let mut input = vec![vec![0; FRAME_SAMPLES]; order.len()];
        for (lane, row) in input.iter_mut().enumerate() {
            row[lane] = (-0.625f32).to_bits();
        }
        let block = ChannelBlock::from_pcm(
            &scene.coded_target_slots(JocObjectCount::Fifteen).unwrap(),
            lineage(),
            &input,
        )
        .unwrap();
        let target_order = [
            SpeakerRole::Lfe,
            SpeakerRole::FrontLeft,
            SpeakerRole::FrontRight,
            SpeakerRole::FrontCenter,
            SpeakerRole::SideLeft,
            SpeakerRole::SideRight,
            SpeakerRole::BackLeft,
            SpeakerRole::BackRight,
            SpeakerRole::WideLeft,
            SpeakerRole::WideRight,
            SpeakerRole::TopFrontLeft,
            SpeakerRole::TopFrontRight,
            SpeakerRole::TopMiddleLeft,
            SpeakerRole::TopMiddleRight,
            SpeakerRole::TopBackLeft,
            SpeakerRole::TopBackRight,
        ];
        for (speaker, row) in target_order
            .iter()
            .zip(block.samples.chunks_exact(FRAME_SAMPLES))
        {
            let position = order.iter().position(|role| role == speaker).unwrap();
            assert_eq!(row[position], -0.625);
            assert_eq!(row.iter().filter(|&&v| v != 0.0).count(), 1);
        }
        input[0][0] = f32::NAN.to_bits();
        assert!(matches!(
            ChannelBlock::from_pcm(
                &scene.coded_target_slots(JocObjectCount::Fifteen).unwrap(),
                lineage(),
                &input
            ),
            Err(FixedChannelRenderError::PcmSample)
        ));
        assert!(matches!(
            ChannelBlock::from_pcm(
                &scene.coded_target_slots(JocObjectCount::Fifteen).unwrap(),
                lineage(),
                &input[1..]
            ),
            Err(FixedChannelRenderError::PcmShape)
        ));
    }
}
