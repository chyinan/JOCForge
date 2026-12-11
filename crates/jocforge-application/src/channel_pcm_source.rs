// pattern: Functional Core
//! Encodes the committed spatial output of a fixed-speaker PCM programme.

use std::{fmt, sync::Arc};

pub use jocforge_domain::frontend::{
    channel_scene::{ChannelLayout, ChannelScene, SpeakerRole},
    job_configuration::{SelectedDrcProfile, SurroundHeightTrim},
};
use jocforge_domain::{
    analysis::{
        owner::AnalysisOwnerRoot,
        source_analysis::{SpatialSourceAnalysisInput, prepare_source_analysis},
    },
    codec::{
        frame_syntax::bind_selected_bsi_drc_fields,
        owner::{CodecOwnerProposal, CodecOwnerRoot},
        selected_frame_trial::{
            SelectedBsiInformationInput, SelectedBsiInput, SelectedBsiMixingInput,
        },
        source_frame_writer::SelectedSourceFrameCandidate,
    },
    drc::NoneDrcOwnerRoot,
    integrity::programme_owner::IntegrityProgrammeOwner,
    joc::{
        JocObjectCount,
        emdf::{
            metadata_bodies::assemble_metadata_bodies_for_drc,
            metadata_owner::{MetadataOwner, MetadataSourceProposal, MetadataStageInput},
        },
        oamd::reader_target::ReaderTargetUpdateReceipt,
        programme_state::{
            SelectedJocState, stage_selected_joc_source_with_transaction_for_profile,
        },
    },
    meter::{
        measurement_dependents::MeasurementDependentOwnerInputs,
        prepared_job_identity::PreparedJobInputIdentity,
    },
    profile::ResolvedEncodingProfile,
    publication::OutputSourceAfterProposal,
    spatial::{QmfReceiverFunctionalProvider, spatial_audio_state::SelectedJocQmfProjection},
    timeline::{PublicationDisposition, publication_for_source, source_for_callback},
    transaction::{AttemptId, CallbackTransactionId, ProgrammeId},
};
pub use jocforge_domain::{
    meter::prepared_job_identity::{PreparedInputResourceIdentity, PreparedPcmProvenance},
    spatial::{fixed_channel_renderer::FixedChannelRenderer, post_window_fanout::CallbackPhase},
    timeline::{AdmSampleCount, programme_counts},
};

use crate::{
    codec_source_bridge::validate_source_identity,
    integrity_source_bridge::{protect_metadata_source_for_frame, stage_integrity_after_f12},
    output_publication::{
        AdmittedProductionPlan, ProgrammeOutputBinding, ProgrammeOutputFinalizeProposal,
        prepare_output_finalize,
    },
    source_analysis_bridge::SelectedSourceAnalysisProviders,
    source_frame_bridge::prepare_frame_for_source,
};

/// Programme-lifetime codec, metadata, analysis, DRC and integrity histories.
pub struct ChannelPcmSources {
    programme: ProgrammeId,
    attempt: AttemptId,
    identity: Arc<PreparedJobInputIdentity>,
    profile: ResolvedEncodingProfile,
    profiles: [SelectedDrcProfile; 2],
    analysis_parameters: SelectedSourceAnalysisProviders,
    analysis: Box<AnalysisOwnerRoot>,
    dynamics: NoneDrcOwnerRoot,
    joc: SelectedJocState,
    metadata: MetadataOwner,
    integrity: IntegrityProgrammeOwner,
    codec: CodecOwnerRoot,
}

fn stage_error<T: fmt::Debug>(stage: &'static str) -> impl FnOnce(T) -> String {
    move |error| format!("{stage}: {error:?}")
}

impl ChannelPcmSources {
    /// Starts the independent source owners against the same measured PCM input and F15 plan.
    pub fn new(
        identity: Arc<PreparedJobInputIdentity>,
        plan: &AdmittedProductionPlan,
        profile: ResolvedEncodingProfile,
        profiles: [SelectedDrcProfile; 2],
        measurement: MeasurementDependentOwnerInputs,
        objects: JocObjectCount,
    ) -> Result<Self, String> {
        let output = plan.output_binding();
        let programme = output.programme_id().clone();
        let attempt = output.attempt_id();
        let (receipt, dynamics, id1) = measurement.into_parts();
        if !plan.is_bound_to_identity(&programme, &identity)
            || plan.resolved_profile() != profile
            || identity.pcm_drc_profiles() != Some(profiles)
            || !profile.joc_reconstruction_layout().uses_five_carriers()
            || receipt.programme_id() != &programme
            || receipt.attempt() != attempt
            || receipt.input_sha256() != &identity.resource().input_sha256()
            || receipt.config_sha256() != &identity.normalized_configuration().config_sha256()
            || output.output_configuration().frame_bytes()
                != profile
                    .codec_rate()
                    .frame_bytes()
                    .ok_or("unsupported PCM codec rate")? as u32
        {
            return Err("PCM codec or measurement admission mismatch".into());
        }
        let source_count = output.output_configuration().expected_sources();
        let providers = plan.source_providers();
        let metadata_provider = providers.metadata_owner();
        let metadata = MetadataOwner::new_for_profile(
            id1,
            source_count,
            metadata_provider.provider_file(),
            metadata_provider.wrapper_file(),
            profile,
        )
        .map_err(stage_error("metadata cold state"))?;
        let integrity = IntegrityProgrammeOwner::cold_from_provider_for_rate(
            programme.as_str(),
            attempt.value(),
            source_count,
            providers.keyless_integrity(),
            profile.codec_rate(),
        )
        .map_err(stage_error("integrity cold state"))?;
        let analysis = Box::new(AnalysisOwnerRoot::cold_for_prepared_input(Arc::clone(
            &identity,
        )));
        let dynamics = dynamics
            .with_profiles(profiles)
            .with_spatial_receiver_input();
        let codec = CodecOwnerRoot::cold_for_rate(profile.codec_rate())
            .map_err(stage_error("codec cold state"))?;
        Ok(Self {
            programme,
            attempt,
            identity,
            profile,
            profiles,
            analysis,
            dynamics,
            analysis_parameters: SelectedSourceAnalysisProviders::load_approved()
                .map_err(stage_error("analysis parameters"))?,
            joc: SelectedJocState::cold_with_object_count(objects),
            metadata,
            integrity,
            codec,
        })
    }

    /// Stages one real spatial source and installs its after-values after F15 accepts the frame.
    pub fn encode_source(
        &mut self,
        plan: &AdmittedProductionPlan,
        projection: &SelectedJocQmfProjection,
        reader: &ReaderTargetUpdateReceipt,
        qmf: &QmfReceiverFunctionalProvider,
        append: impl FnOnce(
            &MetadataSourceProposal,
            &SelectedSourceFrameCandidate<'_>,
            &CodecOwnerRoot,
        ) -> Result<(OutputSourceAfterProposal, CodecOwnerProposal), String>,
    ) -> Result<OutputSourceAfterProposal, String> {
        let callback = projection.transaction_id();
        let index = projection.source_index();
        if callback.programme_id() != &self.programme
            || callback.attempt_id() != self.attempt
            || source_for_callback(callback.callback_index()) != Some(index)
            || index.value() != self.codec.generation().value()
            || !plan.is_bound_to_identity(&self.programme, &self.identity)
        {
            return Err("PCM spatial source identity or clock mismatch".into());
        }
        let transaction = CallbackTransactionId::new(&format!("pcm-source-{}", index.value()))
            .map_err(stage_error("source transaction"))?;
        let parent = CallbackTransactionId::new(&format!(
            "pcm-callback-{}",
            callback.callback_index().value()
        ))
        .map_err(stage_error("callback transaction"))?;
        let providers = plan.source_providers();
        let mut analysis = prepare_source_analysis(SpatialSourceAnalysisInput {
            analysis_before: &self.analysis,
            attempt_id: self.attempt,
            transaction_id: transaction.clone(),
            projection,
            previous_short: *self.codec.previous_short(),
            providers: self.analysis_parameters.providers(),
        })
        .map_err(stage_error("source analysis"))?;
        let shared = analysis
            .shared_analysis()
            .ok_or("missing shared PCM analysis")?;
        let drc = self
            .dynamics
            .prepare_source_frame(shared, callback)
            .map_err(stage_error("source DRC"))?;
        validate_source_identity(&self.programme, &self.identity, shared, drc.after_root())
            .map_err(stage_error("codec lineage"))?;
        let drc_fields = bind_selected_bsi_drc_fields(shared, drc.after_root())
            .map_err(stage_error("DRC fields"))?;
        // The selected Lo/Ro preset carries -3 dB centre and surround levels in both downmixes.
        let bsi = SelectedBsiInput::from_drc_fields(
            shared,
            &drc_fields,
            SelectedBsiMixingInput {
                preferred_downmix_mode: 2,
                ltrt_center_mix_level: 4,
                loro_center_mix_level: 4,
                ltrt_surround_mix_level: 4,
                loro_surround_mix_level: 4,
            },
            SelectedBsiInformationInput {
                bitstream_mode: 0,
                copyright: true,
                original_bitstream: true,
                surround_ex_mode: 0,
                source_sample_rate_code: 0,
            },
        )
        .map_err(stage_error("codec BSI"))?;
        let joc = stage_selected_joc_source_with_transaction_for_profile(
            &self.joc,
            projection,
            transaction.clone(),
            qmf,
            providers.fit_score(),
            providers.representation_retry(),
            self.profile,
        )
        .map_err(stage_error("JOC coefficient fitting"))?;
        joc.gtc_owner_receipt_for_parent(&self.joc, &transaction, parent.clone())
            .map_err(stage_error("JOC owner"))?;
        let bodies = assemble_metadata_bodies_for_drc(
            self.profiles,
            projection,
            reader,
            joc.id14_body().clone(),
        )
        .map_err(stage_error("spatial metadata bodies"))?;
        let au_index = match publication_for_source(index).map_err(stage_error("source clock"))? {
            PublicationDisposition::Suppressed { .. } => None,
            PublicationDisposition::Published(consumption) => Some(consumption.au),
        };
        let mut metadata = self
            .metadata
            .stage_source(MetadataStageInput {
                au_index,
                transaction_id: transaction.clone(),
                bodies,
            })
            .map_err(stage_error("metadata queues"))?;
        let protected =
            protect_metadata_source_for_frame(&mut metadata, providers.keyless_integrity())
                .map_err(stage_error("EMDF integrity"))?;
        let frame = prepare_frame_for_source(
            &self.programme,
            &self.identity,
            self.profile.codec_rate(),
            &mut analysis,
            drc.after_root(),
            &metadata,
            &bsi,
            Arc::new(providers.bap().clone()),
        )
        .map_err(stage_error("codec frame"))?;
        let integrity = stage_integrity_after_f12(
            &self.integrity,
            &metadata,
            &protected,
            &frame,
            providers.keyless_integrity(),
            &self.programme,
            self.attempt,
            &transaction,
        )
        .map_err(stage_error("frame integrity"))?;
        let (output, codec) = append(&metadata, &frame, &self.codec)?;
        codec
            .gtc_receipt(&self.codec, parent.clone())
            .map_err(stage_error("codec owner"))?;
        drop(frame);
        let analysis = analysis
            .into_parent_proposal_for_parent_callback(&self.analysis, &transaction, parent.clone())
            .map_err(stage_error("analysis owner"))?;
        let drc = self
            .dynamics
            .prepare_replacement_for_parent_callback(
                drc.into_parts().4,
                &transaction,
                parent.clone(),
            )
            .map_err(stage_error("DRC owner"))?;
        let metadata = metadata
            .into_parent_handoff_for_parent_callback(&self.metadata, &transaction, parent)
            .map_err(stage_error("metadata owner"))?;
        *self.analysis = analysis.into_parts().0;
        self.dynamics = drc.into_parts().0;
        self.metadata = metadata.into_parts().0;
        self.joc = joc.into_parts().0;
        self.integrity = integrity.into_parts().0;
        self.codec = *codec.after_state();
        Ok(output)
    }

    /// Closes integrity and metadata at the exact source count and checks the pending writer ledger.
    pub fn finish(
        mut self,
        output: &ProgrammeOutputBinding,
    ) -> Result<ProgrammeOutputFinalizeProposal, String> {
        let sources = output.output_configuration().expected_sources();
        if self.codec.generation().value() != sources
            || output.next_source_index().value() != sources
        {
            return Err("fixed PCM source clocks did not reach EOF".into());
        }
        self.integrity
            .finalize()
            .map_err(stage_error("integrity EOF"))?;
        let eof = self
            .metadata
            .prepare_eof(sources)
            .map_err(stage_error("metadata EOF"))?;
        let finalize = prepare_output_finalize(output, &eof).map_err(stage_error("output EOF"))?;
        let tx = CallbackTransactionId::new("pcm-eof").map_err(stage_error("EOF transaction"))?;
        let (metadata, receipt) = eof
            .into_parent_handoff(&self.metadata, tx)
            .map_err(stage_error("metadata EOF handoff"))?
            .into_parts();
        if metadata.state_reference().generation() != receipt.after_generation() {
            return Err("metadata EOF generation mismatch".into());
        }
        Ok(finalize)
    }
}
