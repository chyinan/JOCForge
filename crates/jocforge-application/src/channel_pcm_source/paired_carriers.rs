// pattern: Functional Core
//! Prepares seven source-bound carrier windows and their ID14 coefficients.

use super::{ChannelPcmSources, stage_error};
use crate::{
    codec_source_bridge::Flat7xD0BsiSourceInputs,
    flat7x_pair_source::{Flat7xD0SourceGenerationReceipt, Flat7xPairSourceBinding},
    integrity_source_bridge::F14kSourceCandidate,
    output_publication::AdmittedSourceProviders,
    source_analysis_bridge::SelectedSourceAnalysisProviders,
    source_frame_bridge::{
        Flat7xD0PcmSourceExtent, Flat7xSceneMix, Flat7xSourcePcmProjection, SevenCarrierQmfState,
        bind_pcm_source_role_map, stage_flat7x_seven_carrier_coefficient_fit,
        stage_flat7x_seven_carrier_windows,
    },
};
use jocforge_domain::{
    analysis::source_frame::SharedAnalysisIdentity,
    codec::{
        flat7x_d0_pcm_source::Flat7xD0OverlapHistory, owner::CodecOwnerRoot,
        source_frame_writer::SelectedSourceFrameCandidate,
    },
    integrity::programme_owner::{IntegrityF12SourceReceipts, IntegrityProgrammeOwner},
    joc::{
        JocObjectCount,
        emdf::metadata_owner::MetadataSourceProposal,
        programme_state::{
            SelectedJocAfterProposal, stage_selected_joc_source_with_seven_carrier_fit,
        },
    },
    profile::Flat7xI0D0TargetPlan,
    spatial::{
        QmfMathematicalFftProvider, QmfReceiverFunctionalProvider,
        spatial_audio_state::SelectedJocQmfProjection,
    },
    transaction::CallbackTransactionId,
};

/// The delayed, aligned PCM carriers produced for one source index by the fixed-channel renderer.
#[derive(Clone, Copy)]
pub struct ChannelPairInput<'a> {
    pub mix: &'a Flat7xSceneMix,
    pub extent: Flat7xD0PcmSourceExtent,
    pub fft: &'a QmfMathematicalFftProvider,
}

pub(super) struct FittedChannelPair<'a> {
    pub projection: Flat7xSourcePcmProjection<'a>,
    pub generation: Flat7xD0SourceGenerationReceipt,
    pub joc_after: SelectedJocAfterProposal,
}

impl ChannelPcmSources {
    pub(super) fn fit_pair<'pcm>(
        &self,
        carriers: ChannelPairInput<'pcm>,
        spatial: &SelectedJocQmfProjection,
        shared: &SharedAnalysisIdentity,
        transaction: &CallbackTransactionId,
        qmf: &QmfReceiverFunctionalProvider,
        providers: &AdmittedSourceProviders<'_>,
    ) -> Result<FittedChannelPair<'pcm>, String> {
        let target = Flat7xI0D0TargetPlan::for_layout(
            self.profile.codec_rate(),
            self.profile.joc_reconstruction_layout(),
        )
        .ok_or("unsupported PCM carrier pair")?;
        let callback = spatial.transaction_id();
        let receipt =
            bind_pcm_source_role_map(&self.identity, target, callback, transaction, shared)
                .map_err(stage_error("fixed carrier role map"))?;
        let projection =
            Flat7xSourcePcmProjection::from_scene_mix(receipt, carriers.extent, carriers.mix)
                .map_err(stage_error("fixed carrier source"))?;
        let generation = self
            .codec
            .issue_flat7x_d0_source_generation_receipt(
                transaction.clone(),
                callback.clone(),
                shared,
            )
            .map_err(stage_error("paired source generation"))?;
        let initial;
        let before = if let Some(history) = self.joc.fit().seven_carrier_qmf_state() {
            history
        } else {
            initial = SevenCarrierQmfState::cold();
            &initial
        };
        let windows = stage_flat7x_seven_carrier_windows(&projection, before, qmf, carriers.fft)
            .map_err(stage_error("seven carrier QMF windows"))?;
        let fit = stage_flat7x_seven_carrier_coefficient_fit(
            self.profile,
            self.joc.fit(),
            spatial,
            &windows,
            qmf,
            providers.fit_score(),
        )
        .map_err(stage_error("seven carrier coefficient fit"))?;
        let joc_after = stage_selected_joc_source_with_seven_carrier_fit(
            &self.joc,
            spatial,
            transaction,
            fit.fit(),
            &generation,
            providers.representation_retry(),
            self.profile,
        )
        .map_err(stage_error("seven carrier JOC source"))?;
        Ok(FittedChannelPair {
            projection,
            generation,
            joc_after,
        })
    }
}

/// The source owners and validated frame expected by a PCM output sink.
pub struct ChannelPcmPublication<'a> {
    pub metadata: &'a MetadataSourceProposal,
    pub frame: &'a SelectedSourceFrameCandidate<'a>,
    pub codec: &'a CodecOwnerRoot,
    pub route: ChannelPcmOutputRoute<'a>,
}

pub enum ChannelPcmOutputRoute<'a> {
    /// A single-independent source, or one of the two suppressed pair sources.
    Single {
        integrity_after: IntegrityProgrammeOwner,
        receipts: Box<IntegrityF12SourceReceipts>,
        pair_history: Option<Box<Flat7xD0OverlapHistory>>,
    },
    /// Both complete frames and their common integrity proposal are produced together.
    Pair(Box<ChannelPairPublication<'a>>),
}

pub struct ChannelPairPublication<'a> {
    pub binding: Flat7xPairSourceBinding<'a>,
    pub bsi: Flat7xD0BsiSourceInputs,
    pub generation: Flat7xD0SourceGenerationReceipt,
    pub integrity: &'a IntegrityProgrammeOwner,
    pub protected: &'a F14kSourceCandidate,
    pub analysis: &'a SelectedSourceAnalysisProviders,
    pub object_count: JocObjectCount,
}
