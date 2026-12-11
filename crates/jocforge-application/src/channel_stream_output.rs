// pattern: Functional Core
//! Stages a single complete fixed-speaker access unit for a streaming host.

use crate::flat7x_pair_source::{Flat7xPairD0PcmFrameCandidate, Flat7xPairI0FrameCandidate};
use crate::output_publication::validate_frame_for_input;
use jocforge_domain::{
    codec::{
        flat7x_d0_pcm_source::Flat7xD0OverlapHistory,
        owner::{CodecOwnerProposal, CodecOwnerRoot},
        source_frame_writer::SelectedSourceFrameCandidate,
    },
    integrity::programme_owner::{Flat7xI0D0F12PairReceipts, IntegrityF12SourceReceipts},
    joc::emdf::metadata_owner::MetadataSourceProposal,
    meter::prepared_job_identity::PreparedJobInputIdentity,
    publication::StreamPairFrames,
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
        self.validate_source(metadata, frame, integrity)?;
        if integrity.dispatch().emdf_container_start() != frame.frame().emdf_container_start() {
            return Err("stream frame EMDF placement mismatch".into());
        }
        let proposal = codec
            .stage_stream_source(
                &frame.accepted_codec_frame(),
                &frame.codec_short_flags(),
                integrity,
            )
            .map_err(|error| format!("stream codec commit: {error:?}"))?;
        if integrity.au().published() {
            self.pending = Some(frame.frame().frame_bytes().to_vec());
            self.published += 1;
        }
        self.sources = proposal.after_state().generation().value();
        Ok(proposal)
    }

    fn validate_source(
        &self,
        metadata: &MetadataSourceProposal,
        frame: &SelectedSourceFrameCandidate<'_>,
        integrity: &IntegrityF12SourceReceipts,
    ) -> Result<(), String> {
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
        {
            return Err("stream output source identity or publication order mismatch".into());
        }
        validate_frame_for_input(&self.programme, &self.input, metadata, frame)
            .map_err(|error| error.to_string())
    }

    /// Advances codec state and the real overlap of a priming source without queuing an AU.
    pub fn accept_suppressed_pair(
        &mut self,
        metadata: &MetadataSourceProposal,
        frame: &SelectedSourceFrameCandidate<'_>,
        codec: &CodecOwnerRoot,
        integrity: &IntegrityF12SourceReceipts,
        history: &Flat7xD0OverlapHistory,
    ) -> Result<CodecOwnerProposal, String> {
        self.validate_source(metadata, frame, integrity)?;
        if integrity.au().published()
            || integrity.dispatch().emdf_container_start().is_some()
            || frame.frame().emdf_container_start().is_some()
        {
            return Err("paired stream priming source has published metadata".into());
        }
        let proposal = codec
            .stage_suppressed_stream_pair(
                &frame.accepted_codec_frame(),
                &frame.codec_short_flags(),
                integrity,
                history,
            )
            .map_err(|e| format!("paired stream priming source: {e:?}"))?;
        self.sources = proposal.after_state().generation().value();
        Ok(proposal)
    }

    /// Joins the paired source and stages one complete I0 followed by its dependent D0 frame.
    pub fn accept_pair(
        &mut self,
        metadata: &MetadataSourceProposal,
        frame: &SelectedSourceFrameCandidate<'_>,
        codec: &CodecOwnerRoot,
        i0: &Flat7xPairI0FrameCandidate,
        d0: &Flat7xPairD0PcmFrameCandidate,
        integrity: &Flat7xI0D0F12PairReceipts,
    ) -> Result<CodecOwnerProposal, String> {
        self.validate_source(metadata, frame, integrity.i0())?;
        let placement = d0.block2_placement_receipt();
        if i0.source_identity() != frame.numeric_plan_receipt().identity()
            || i0.source_role_map_receipt() != d0.source_role_map_receipt()
            || i0.source_generation_receipt() != placement.source_generation_receipt()
            || i0.source_extent() != d0.source_extent()
            || metadata.receipt().au_index() != Some(placement.au_index())
            || metadata.receipt().payload_sequence() != placement.payload_sequence()
            || d0.emdf_container_start().is_none()
            || integrity.d0().dispatch().emdf_container_start() != d0.emdf_container_start()
        {
            return Err("stream pair source, generation or D0 placement mismatch".into());
        }
        let pair = StreamPairFrames {
            i0: i0.i0_frame().frame_bytes(),
            d0: d0.frame_candidate().frame().frame_bytes(),
            target: i0.target(),
            d0_container_bytes: placement.container_bytes(),
            metadata,
            integrity,
            generation: placement.source_generation_receipt(),
        };
        let proposal = codec
            .stage_stream_pair(&pair, &frame.codec_short_flags(), d0.after_history())
            .map_err(|e| format!("paired stream codec commit: {e:?}"))?;
        let mut au = Vec::with_capacity(pair.i0.len() + pair.d0.len());
        au.extend_from_slice(pair.i0);
        au.extend_from_slice(pair.d0);
        self.pending = Some(au);
        self.published += 1;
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
