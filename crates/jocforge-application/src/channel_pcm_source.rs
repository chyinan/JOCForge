// pattern: Functional Core
//! Encodes the committed spatial output of a fixed-speaker PCM programme.

mod stream;
pub use stream::StreamPcmSources;

use std::{fmt, sync::Arc};
mod paired_carriers;
use crate::{
    codec_source_bridge::flat7x_bsi_for_source,
    flat7x_pair_source::{bind_flat7x_pair_source, stage_flat7x_pair_d0_pcm_block_series},
    integrity_source_bridge::IntegrityF12SourceReceipts,
    output_publication::AdmittedSourceProviders,
    source_frame_bridge::installed_audio_from_flat7x_i0_rows,
};
use jocforge_domain::analysis::source_analysis::prepare_source_analysis_with_installed_audio;
use paired_carriers::FittedChannelPair;
pub use paired_carriers::{
    ChannelPairInput, ChannelPairPublication, ChannelPcmOutputRoute, ChannelPcmPublication,
};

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
    spatial::{
        fixed_channel_renderer::{FixedChannelInputIdentity, FixedChannelRenderer},
        post_window_fanout::CallbackPhase,
    },
    timeline::{
        AdmSampleCount, PCM_CODEC_DELAY_SAMPLES, PcmPresentationTiming, pcm_programme_counts,
        programme_counts,
    },
};

use crate::{
    codec_source_bridge::validate_source_identity,
    integrity_source_bridge::{
        protect_metadata_source_for_frame_with_source_generation, stage_integrity_after_f12,
    },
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
            || receipt.programme_id() != &programme
            || receipt.attempt() != attempt
            || receipt.input_sha256() != &identity.resource().input_sha256()
            || receipt.config_sha256() != &identity.normalized_configuration().config_sha256()
        {
            return Err("PCM codec or measurement admission mismatch".into());
        }
        Self::from_programme_metadata(
            identity,
            profile,
            objects,
            Some(output.output_configuration().expected_sources()),
            plan.source_providers(),
            dynamics,
            id1.into(),
        )
    }

    fn from_programme_metadata(
        identity: Arc<PreparedJobInputIdentity>,
        profile: ResolvedEncodingProfile,
        objects: JocObjectCount,
        source_count: Option<u64>,
        providers: AdmittedSourceProviders<'_>,
        dynamics: NoneDrcOwnerRoot,
        id1: jocforge_domain::joc::emdf::id1_configuration::Id1ProgrammeConfiguration,
    ) -> Result<Self, String> {
        let programme = id1.programme_id().clone();
        let attempt = id1.attempt();
        let profiles = identity
            .pcm_drc_profiles()
            .ok_or("fixed PCM DRC selection missing")?;
        let metadata_provider = providers.metadata_owner();
        let metadata = MetadataOwner::new_for_profile(
            id1,
            source_count,
            metadata_provider.provider_file(),
            metadata_provider.wrapper_file(),
            pcm_metadata_profile(profile)?,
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
        let codec = if profile.joc_reconstruction_layout().uses_seven_carriers() {
            CodecOwnerRoot::cold_for_flat7x(profile.codec_rate())
        } else {
            CodecOwnerRoot::cold_for_rate(profile.codec_rate())
        }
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
        if !plan.is_bound_to_identity(&self.programme, &self.identity) {
            return Err("PCM output plan identity mismatch".into());
        }
        self.encode_with_providers(
            plan.source_providers(),
            projection,
            reader,
            qmf,
            |metadata, frame, codec, _| append(metadata, frame, codec),
        )
    }

    pub(crate) fn encode_with_providers<T>(
        &mut self,
        providers: AdmittedSourceProviders<'_>,
        projection: &SelectedJocQmfProjection,
        reader: &ReaderTargetUpdateReceipt,
        qmf: &QmfReceiverFunctionalProvider,
        append: impl FnOnce(
            &MetadataSourceProposal,
            &SelectedSourceFrameCandidate<'_>,
            &CodecOwnerRoot,
            &IntegrityF12SourceReceipts,
        ) -> Result<(T, CodecOwnerProposal), String>,
    ) -> Result<T, String> {
        self.encode_routed(providers, projection, reader, qmf, None, |publication| {
            let ChannelPcmOutputRoute::Single {
                integrity_after,
                receipts,
                pair_history: None,
            } = publication.route
            else {
                return Err("single-independent sink received dependent audio".into());
            };
            let (output, codec) = append(
                publication.metadata,
                publication.frame,
                publication.codec,
                &receipts,
            )?;
            Ok((output, codec, integrity_after))
        })
    }

    /// Encodes both streams from the same source and installs DSP history after pair acceptance.
    pub fn encode_paired_source<T>(
        &mut self,
        plan: &AdmittedProductionPlan,
        projection: &SelectedJocQmfProjection,
        reader: &ReaderTargetUpdateReceipt,
        qmf: &QmfReceiverFunctionalProvider,
        carriers: ChannelPairInput<'_>,
        append: impl FnOnce(
            ChannelPcmPublication<'_>,
        ) -> Result<(T, CodecOwnerProposal, IntegrityProgrammeOwner), String>,
    ) -> Result<T, String> {
        if !plan.is_bound_to_identity(&self.programme, &self.identity) {
            return Err("paired PCM output plan identity mismatch".into());
        }
        self.encode_routed(
            plan.source_providers(),
            projection,
            reader,
            qmf,
            Some(carriers),
            append,
        )
    }

    fn encode_routed<T>(
        &mut self,
        providers: AdmittedSourceProviders<'_>,
        projection: &SelectedJocQmfProjection,
        reader: &ReaderTargetUpdateReceipt,
        qmf: &QmfReceiverFunctionalProvider,
        carriers: Option<ChannelPairInput<'_>>,
        append: impl FnOnce(
            ChannelPcmPublication<'_>,
        ) -> Result<(T, CodecOwnerProposal, IntegrityProgrammeOwner), String>,
    ) -> Result<T, String> {
        let callback = projection.transaction_id();
        let index = projection.source_index();
        if callback.programme_id() != &self.programme
            || callback.attempt_id() != self.attempt
            || source_for_callback(callback.callback_index()) != Some(index)
            || index.value() != self.codec.generation().value()
            || self
                .profile
                .joc_reconstruction_layout()
                .uses_seven_carriers()
                != carriers.is_some()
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
        let analysis_input = SpatialSourceAnalysisInput {
            analysis_before: &self.analysis,
            attempt_id: self.attempt,
            transaction_id: transaction.clone(),
            projection,
            previous_short: *self.codec.previous_short(),
            providers: self.analysis_parameters.providers(),
        };
        let mut analysis = match &carriers {
            Some(pair) => {
                let audio =
                    installed_audio_from_flat7x_i0_rows(index, pair.mix.pcm_view().i0().rows())
                        .map_err(stage_error("paired PCM analysis rows"))?;
                prepare_source_analysis_with_installed_audio(analysis_input, &audio)
            }
            None => prepare_source_analysis(analysis_input),
        }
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
        let mixing = SelectedBsiMixingInput {
            preferred_downmix_mode: 2,
            ltrt_center_mix_level: 4,
            loro_center_mix_level: 4,
            ltrt_surround_mix_level: 4,
            loro_surround_mix_level: 4,
        };
        let bsi = SelectedBsiInput::from_drc_fields(
            shared,
            &drc_fields,
            mixing,
            SelectedBsiInformationInput {
                bitstream_mode: 0,
                copyright: true,
                original_bitstream: true,
                surround_ex_mode: 0,
                source_sample_rate_code: 0,
            },
        )
        .map_err(stage_error("codec BSI"))?;
        let (joc, pair) = if let Some(carriers) = carriers {
            let FittedChannelPair {
                projection: pcm,
                generation,
                joc_after,
            } = self.fit_pair(
                carriers,
                projection,
                shared.identity(),
                &transaction,
                qmf,
                &providers,
            )?;
            let bsi = flat7x_bsi_for_source(
                shared,
                drc.after_root(),
                pcm.role_map_receipt().target(),
                mixing,
            )
            .map_err(stage_error("pair BSI"))?;
            (joc_after, Some((pcm, generation, bsi)))
        } else {
            (
                stage_selected_joc_source_with_transaction_for_profile(
                    &self.joc,
                    projection,
                    transaction.clone(),
                    qmf,
                    providers.fit_score(),
                    providers.representation_retry(),
                    self.profile,
                )
                .map_err(stage_error("JOC coefficient fitting"))?,
                None,
            )
        };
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
        let protected = protect_metadata_source_for_frame_with_source_generation(
            &mut metadata,
            providers.keyless_integrity(),
            pair.as_ref().map(|(_, generation, _)| generation.clone()),
        )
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
        let single_integrity = || {
            stage_integrity_after_f12(
                &self.integrity,
                &metadata,
                &protected,
                &frame,
                providers.keyless_integrity(),
                &self.programme,
                self.attempt,
                &transaction,
            )
            .map_err(stage_error("frame integrity"))
            .map(crate::integrity_source_bridge::IntegrityGtcF12SourceProposal::into_parts)
        };
        let route = if let Some((pcm, generation, bsi)) = pair {
            let binding = bind_flat7x_pair_source(self.profile, &pcm, frame.numeric_plan_receipt())
                .map_err(stage_error("pair source binding"))?;
            if au_index.is_none() {
                let history = self
                    .codec
                    .d0_overlap_history()
                    .ok_or("missing PCM dependent overlap")?;
                let blocks = stage_flat7x_pair_d0_pcm_block_series(
                    &binding,
                    history,
                    self.analysis_parameters.providers().transform,
                )
                .map_err(stage_error("suppressed dependent history"))?;
                let (integrity_after, receipts, _) = single_integrity()?;
                ChannelPcmOutputRoute::Single {
                    integrity_after,
                    receipts: Box::new(receipts),
                    pair_history: Some(Box::new(*blocks.after_history())),
                }
            } else {
                ChannelPcmOutputRoute::Pair(Box::new(ChannelPairPublication {
                    binding,
                    bsi,
                    generation,
                    integrity: &self.integrity,
                    protected: &protected,
                    analysis: &self.analysis_parameters,
                    object_count: self.joc.fit().object_count(),
                }))
            }
        } else {
            let (integrity_after, receipts, _) = single_integrity()?;
            ChannelPcmOutputRoute::Single {
                integrity_after,
                receipts: Box::new(receipts),
                pair_history: None,
            }
        };
        let (output, codec, integrity_after) = append(ChannelPcmPublication {
            metadata: &metadata,
            frame: &frame,
            codec: &self.codec,
            route,
        })?;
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
        self.integrity = integrity_after;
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

/// Selects the layout's wire wrapper independently of the codec provider's admission profile.
pub fn pcm_metadata_profile(
    profile: ResolvedEncodingProfile,
) -> Result<ResolvedEncodingProfile, String> {
    use jocforge_domain::profile::{EncodingProfile, resolve_selected_profile};
    let layout = profile.joc_reconstruction_layout();
    resolve_selected_profile(
        &EncodingProfile::selected_with_rate_and_carriage_and_joc_reconstruction_layout(
            profile.codec_rate(),
            layout.default_emdf_signalling(),
            layout,
        ),
    )
    .map_err(stage_error("PCM EMDF signalling"))
}
