// pattern: Functional Core
//! Stages a single complete fixed-speaker access unit for a streaming host.

use crate::output_publication::validate_frame_for_input;
use jocforge_domain::{
    codec::{
        owner::{CodecOwnerProposal, CodecOwnerRoot},
        source_frame_writer::SelectedSourceFrameCandidate,
    },
    integrity::programme_owner::IntegrityF12SourceReceipts,
    joc::emdf::metadata_owner::MetadataSourceProposal,
    meter::prepared_job_identity::PreparedJobInputIdentity,
    transaction::{AttemptId, ProgrammeId},
};
use std::sync::Arc;

/// The active attempt's next source position and its single pending access unit.
pub struct StreamAuSink {
    programme: ProgrammeId,
    attempt: AttemptId,
    input: Arc<PreparedJobInputIdentity>,
    sources: u64,
    published: u64,
    pending: Option<Vec<u8>>,
}

impl StreamAuSink {
    /// Starts an empty output queue for one admitted stream epoch.
    pub fn new(
        programme: ProgrammeId,
        attempt: AttemptId,
        input: Arc<PreparedJobInputIdentity>,
    ) -> Self {
        Self {
            programme,
            attempt,
            input,
            sources: 0,
            published: 0,
            pending: None,
        }
    }

    /// Validates the same-source metadata, complete codec frame and integrity receipts before staging.
    pub fn accept(
        &mut self,
        metadata: &MetadataSourceProposal,
        frame: &SelectedSourceFrameCandidate<'_>,
        codec: &CodecOwnerRoot,
        integrity: &IntegrityF12SourceReceipts,
    ) -> Result<CodecOwnerProposal, String> {
        if self.pending.is_some() {
            return Err("take the pending access unit before submitting another frame".into());
        }
        let receipt = integrity.au().identity();
        let source_key = frame.numeric_plan_receipt().identity().source_stage_key();
        if receipt.programme_id != self.programme.as_str()
            || receipt.attempt != self.attempt.value()
            || receipt.source_index.value() != self.sources
            || receipt.transaction_id != source_key.transaction_id().as_str()
            || receipt.dispatch != metadata.receipt().dispatch()
            || receipt.au_index != metadata.receipt().au_index()
            || receipt
                .au_index
                .is_some_and(|index| index.value() != self.published)
            || integrity.dispatch().emdf_container_start() != frame.frame().emdf_container_start()
        {
            return Err("stream output source identity or publication order mismatch".into());
        }
        validate_frame_for_input(&self.programme, &self.input, metadata, frame)
            .map_err(|error| error.to_string())?;
        let proposal = codec
            .stage_stream_source(
                &frame.accepted_codec_frame(),
                &frame.codec_short_flags(),
                integrity,
            )
            .map_err(|error| format!("stream codec commit: {error:?}"))?;
        if receipt.au_index.is_some() {
            self.pending = Some(frame.frame().frame_bytes().to_vec());
            // Published indices follow two suppressed sources, so this cannot wrap.
            self.published += 1;
        }
        self.sources = proposal.after_state().generation().value();
        Ok(proposal)
    }

    /// Transfers the complete AU after the parent has committed its source-owner proposals.
    pub fn take(&mut self) -> Option<Vec<u8>> {
        self.pending.take()
    }

    /// Checks the terminal counts once the producer knows the real programme extent.
    pub fn finish(&self, expected_sources: u64, expected_published: u64) -> Result<(), String> {
        if self.sources != expected_sources || self.published != expected_published {
            return Err(format!(
                "stream output ended with {} sources and {} access units; expected {expected_sources} and {expected_published}",
                self.sources, self.published
            ));
        }
        Ok(())
    }
}
