// pattern: Functional Core
//! Source owners and packet publication for a live fixed-channel epoch.

use super::{ChannelPairInput, ChannelPcmPublication, ChannelPcmSources, stage_error};
use crate::{
    channel_stream_output::StreamAuSink,
    output_publication::{
        AdmittedSourceProviders, StreamSourcePlan, validate_eof_writer_dispositions,
    },
};
use jocforge_domain::programme_metadata::DeclaredProgrammeMetadata;
use jocforge_domain::{
    codec::owner::CodecOwnerProposal,
    integrity::programme_owner::IntegrityProgrammeOwner,
    joc::{JocObjectCount, oamd::reader_target::ReaderTargetUpdateReceipt},
    meter::prepared_job_identity::PreparedJobInputIdentity,
    profile::ResolvedEncodingProfile,
    spatial::{QmfReceiverFunctionalProvider, spatial_audio_state::SelectedJocQmfProjection},
    transaction::{AttemptId, CallbackTransactionId, ProgrammeId},
};
use std::sync::Arc;

/// A live source encoder whose metadata and packet ledger are bound to a declared epoch.
pub struct StreamPcmSources {
    owners: ChannelPcmSources,
    plan: StreamSourcePlan,
    output: StreamAuSink,
}

impl StreamPcmSources {
    pub fn new(
        programme: ProgrammeId,
        attempt: AttemptId,
        identity: Arc<PreparedJobInputIdentity>,
        profile: ResolvedEncodingProfile,
    ) -> Result<Self, String> {
        let declaration =
            DeclaredProgrammeMetadata::new(programme.clone(), attempt, Arc::clone(&identity))
                .map_err(stage_error("live programme declaration"))?;
        let (dynamics, id1) = declaration.into_parts();
        let plan = StreamSourcePlan::new(&programme, attempt, &identity, profile)?;
        let output = StreamAuSink::new(programme, attempt, Arc::clone(&identity));
        let owners = ChannelPcmSources::from_programme_metadata(
            identity,
            profile,
            JocObjectCount::Fifteen,
            None,
            plan.source_providers(),
            dynamics,
            id1,
        )?;
        Ok(Self {
            owners,
            plan,
            output,
        })
    }

    /// Publishes the complete AU only after all source owner proposals commit.
    pub fn encode(
        &mut self,
        projection: &SelectedJocQmfProjection,
        reader: &ReaderTargetUpdateReceipt,
        qmf: &QmfReceiverFunctionalProvider,
    ) -> Result<Option<Vec<u8>>, String> {
        self.owners.encode_with_providers(
            self.plan.source_providers(),
            projection,
            reader,
            qmf,
            |metadata, frame, codec, integrity| {
                self.output
                    .accept(metadata, frame, codec, integrity)
                    .map(|codec| ((), codec))
            },
        )?;
        Ok(self.output.take())
    }

    /// Commits an independent and dependent frame together through the live AU sink.
    pub fn encode_pair(
        &mut self,
        projection: &SelectedJocQmfProjection,
        reader: &ReaderTargetUpdateReceipt,
        qmf: &QmfReceiverFunctionalProvider,
        carriers: ChannelPairInput<'_>,
        append: impl FnOnce(
            ChannelPcmPublication<'_>,
            &mut StreamAuSink,
            AdmittedSourceProviders<'_>,
        ) -> Result<(CodecOwnerProposal, IntegrityProgrammeOwner), String>,
    ) -> Result<Option<Vec<u8>>, String> {
        let plan = &self.plan;
        let sink = &mut self.output;
        self.owners.encode_routed(
            plan.source_providers(),
            projection,
            reader,
            qmf,
            Some(carriers),
            |publication| {
                let (codec, integrity) = append(publication, sink, plan.source_providers())?;
                Ok(((), codec, integrity))
            },
        )?;
        Ok(sink.take())
    }

    pub fn finish(&mut self, sources: u64, published: u64) -> Result<(), String> {
        if self.owners.codec.generation().value() != sources
            || sources.checked_sub(2) != Some(published)
        {
            return Err("live PCM source clock mismatch at EOF".into());
        }
        self.owners
            .integrity
            .finalize_at(sources)
            .map_err(stage_error("live integrity EOF"))?;
        let eof = self
            .owners
            .metadata
            .prepare_eof(sources)
            .map_err(stage_error("live metadata EOF"))?;
        validate_eof_writer_dispositions(sources, &eof)
            .map_err(stage_error("live metadata ledger"))?;
        let tx =
            CallbackTransactionId::new("pcm-live-eof").map_err(stage_error("EOF transaction"))?;
        self.owners.metadata = eof
            .into_parent_handoff(&self.owners.metadata, tx)
            .map_err(stage_error("live metadata EOF commit"))?
            .into_parts()
            .0;
        self.output.finish(sources, published)
    }
}
