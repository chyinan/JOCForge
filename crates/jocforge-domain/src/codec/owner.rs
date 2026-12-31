// pattern: Functional Core
//! Noncommitting codec-owner state for the selected source-frame transition.

use crate::codec::flat7x_d0_pcm_source::Flat7xD0OverlapHistory;
use crate::profile::Flat7xI0D0TargetPlan;
use crate::{
    analysis::source_frame::SharedAnalysisIdentity,
    analysis::structure_refresh::{F07_BLOCKS_PER_FRAME, F07_FULLBAND_LANES},
    codec::frame_size::Eac3FrameSize,
    integrity::{crc16::eac3_crc16, programme_owner::IntegrityF12SourceReceipts},
    publication::{OutputSourceAfterProposal, OutputSourceCommitReceipt},
    timeline::{CodecSourceIndex, FrontendCallbackIndex, PublishedAuIndex, source_for_callback},
    transaction::{
        AttemptId, CallbackLineageIdentity, CallbackTransactionId, GtcOwnerId, GtcOwnerReceipt,
        GtcOwnerReceiptError, GtcOwnerStateSnapshot,
    },
};
use sha2::{Digest, Sha256};

use super::selected_frame_trial::SelectedMainFrameCandidate;

#[cfg(test)]
const FRAME_BYTES: usize = 4_096;
const SUPPRESSED_SOURCE_COUNT: u64 = 2;
const CODEC_OWNER_ID: &str = "codec";
const CODEC_STATE_REF: &str = "owners.codec";

/// Six current short-flag blocks in codec lane order `[L,C,R,Ls,Rs]`.
pub type CodecShortFlags = [[bool; F07_FULLBAND_LANES]; F07_BLOCKS_PER_FRAME];

/// Codec-owner generation, distinct from the source clock owned by GTC.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CodecOwnerGeneration(u64);

impl CodecOwnerGeneration {
    pub const fn value(self) -> u64 {
        self.0
    }
}

/// Flat7x D0 source generation, distinct from both Codec owner and F15 pair generations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xD0SourceGeneration(CodecOwnerGeneration);

impl Flat7xD0SourceGeneration {
    pub const fn value(self) -> u64 {
        self.0.value()
    }
}

/// Source-generation evidence issued by the committed Codec owner for one Flat7x source.
///
/// This counter follows Codec owner transitions and remains distinct from the later F15 source
/// label. Its transaction and analysis identity are retained alongside the generation value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xD0SourceGenerationReceipt {
    source_transaction_id: CallbackTransactionId,
    source_generation: Flat7xD0SourceGeneration,
    codec_owner_after_generation: CodecOwnerGeneration,
    callback_lineage: CallbackLineageIdentity,
    source_index: CodecSourceIndex,
    analysis_generation: crate::analysis::source_frame::AnalysisOwnerGeneration,
}

impl Flat7xD0SourceGenerationReceipt {
    pub fn source_transaction_id(&self) -> &CallbackTransactionId {
        &self.source_transaction_id
    }

    pub const fn source_generation(&self) -> Flat7xD0SourceGeneration {
        self.source_generation
    }

    pub const fn codec_owner_after_generation(&self) -> CodecOwnerGeneration {
        self.codec_owner_after_generation
    }

    pub const fn callback_lineage(&self) -> &CallbackLineageIdentity {
        &self.callback_lineage
    }

    pub const fn source_index(&self) -> CodecSourceIndex {
        self.source_index
    }

    pub const fn analysis_generation(
        &self,
    ) -> crate::analysis::source_frame::AnalysisOwnerGeneration {
        self.analysis_generation
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn with_generation_for_test(&self, generation: u64) -> Self {
        Self {
            source_transaction_id: self.source_transaction_id.clone(),
            source_generation: Flat7xD0SourceGeneration(CodecOwnerGeneration(generation)),
            codec_owner_after_generation: CodecOwnerGeneration(generation),
            callback_lineage: self.callback_lineage.clone(),
            source_index: self.source_index,
            analysis_generation: self.analysis_generation,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn with_analysis_generation_for_test(&self, generation: u64) -> Self {
        Self {
            source_transaction_id: self.source_transaction_id.clone(),
            source_generation: self.source_generation,
            codec_owner_after_generation: self.codec_owner_after_generation,
            callback_lineage: self.callback_lineage.clone(),
            source_index: self.source_index,
            analysis_generation:
                crate::analysis::source_frame::AnalysisOwnerGeneration::from_parent_snapshot(
                    generation,
                ),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn with_codec_owner_generation_for_test(&self, generation: CodecOwnerGeneration) -> Self {
        Self {
            source_transaction_id: self.source_transaction_id.clone(),
            source_generation: self.source_generation,
            codec_owner_after_generation: generation,
            callback_lineage: self.callback_lineage.clone(),
            source_index: self.source_index,
            analysis_generation: self.analysis_generation,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn synthetic_for_test(
        source_transaction_id: CallbackTransactionId,
        source_generation: u64,
        callback_lineage: CallbackLineageIdentity,
        source_index: CodecSourceIndex,
        analysis_generation: u64,
    ) -> Self {
        Self {
            source_transaction_id,
            source_generation: Flat7xD0SourceGeneration(CodecOwnerGeneration(source_generation)),
            codec_owner_after_generation: CodecOwnerGeneration(source_generation),
            callback_lineage,
            source_index,
            analysis_generation:
                crate::analysis::source_frame::AnalysisOwnerGeneration::from_parent_snapshot(
                    analysis_generation,
                ),
        }
    }
}

/// Persistent selected codec state. Source order and transform histories belong to other owners.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CodecOwnerRoot {
    generation: CodecOwnerGeneration,
    codec_rate: crate::profile::CodecRateProfile,
    previous_short: [bool; F07_FULLBAND_LANES],
    d0_overlap_history: Option<Flat7xD0OverlapHistory>,
}

impl CodecOwnerRoot {
    /// Creates the selected codec cold state.
    pub const fn cold() -> Self {
        Self {
            generation: CodecOwnerGeneration(0),
            codec_rate: crate::profile::CodecRateProfile::Kbps1024,
            previous_short: [false; F07_FULLBAND_LANES],
            d0_overlap_history: None,
        }
    }

    pub fn cold_for_rate(
        codec_rate: crate::profile::CodecRateProfile,
    ) -> Result<Self, CodecOwnerStageError> {
        if codec_rate.frame_bytes().is_none() {
            return Err(CodecOwnerStageError::UnsupportedCodecRate);
        }
        Ok(Self {
            generation: CodecOwnerGeneration(0),
            codec_rate,
            previous_short: [false; F07_FULLBAND_LANES],
            d0_overlap_history: None,
        })
    }

    /// Creates the Flat7x source root with the local zeroed D0 overlap-history model.
    pub fn cold_for_flat7x(
        codec_rate: crate::profile::CodecRateProfile,
    ) -> Result<Self, CodecOwnerStageError> {
        let mut root = Self::cold_for_rate(codec_rate)?;
        root.d0_overlap_history = Some(Flat7xD0OverlapHistory::cold());
        Ok(root)
    }

    /// Reconstructs this owner from its cold schema during a programme-origin reset.
    pub fn reset(&mut self) {
        *self = Self {
            generation: CodecOwnerGeneration(0),
            codec_rate: self.codec_rate,
            previous_short: [false; F07_FULLBAND_LANES],
            d0_overlap_history: self
                .d0_overlap_history
                .map(|_| Flat7xD0OverlapHistory::cold()),
        };
    }

    pub const fn generation(&self) -> CodecOwnerGeneration {
        self.generation
    }

    pub const fn previous_short(&self) -> &[bool; F07_FULLBAND_LANES] {
        &self.previous_short
    }

    pub const fn codec_rate(&self) -> crate::profile::CodecRateProfile {
        self.codec_rate
    }

    pub const fn d0_overlap_history(&self) -> Option<&Flat7xD0OverlapHistory> {
        self.d0_overlap_history.as_ref()
    }

    /// Issues the next Flat7x source token from this owner's own committed generation.
    pub fn issue_flat7x_d0_source_generation_receipt(
        &self,
        source_transaction_id: CallbackTransactionId,
        callback_lineage: CallbackLineageIdentity,
        shared_analysis_identity: &SharedAnalysisIdentity,
    ) -> Result<Flat7xD0SourceGenerationReceipt, CodecOwnerStageError> {
        if self.d0_overlap_history.is_none() {
            return Err(CodecOwnerStageError::D0HistoryUnavailable);
        }
        let source_key = shared_analysis_identity.source_stage_key();
        if source_key.attempt_id() != callback_lineage.attempt_id()
            || source_key.transaction_id() != &source_transaction_id
            || source_for_callback(callback_lineage.callback_index())
                != Some(shared_analysis_identity.source_index())
        {
            return Err(CodecOwnerStageError::SourceIdentityMismatch);
        }
        let next_generation = self
            .generation
            .value()
            .checked_add(1)
            .ok_or(CodecOwnerStageError::GenerationOverflow)?;
        Ok(Flat7xD0SourceGenerationReceipt {
            source_transaction_id,
            source_generation: Flat7xD0SourceGeneration(CodecOwnerGeneration(next_generation)),
            codec_owner_after_generation: CodecOwnerGeneration(next_generation),
            callback_lineage,
            source_index: shared_analysis_identity.source_index(),
            analysis_generation: shared_analysis_identity.analysis_after_generation(),
        })
    }

    /// Serializes this complete owner value as the selected canonical JSON preimage.
    ///
    /// Clock and attempt identities are owned by the enclosing GTC source transaction and are
    /// deliberately not part of the persistent Codec owner value.
    pub fn canonical_state_bytes(&self) -> Vec<u8> {
        let [left, center, right, left_surround, right_surround] =
            self.previous_short.map(u8::from);
        match self.d0_overlap_history {
            None => format!(
                "{{\"codec\":{{\"generation\":{}}},\"previous_short\":{{\"i1_words\":[{left},{center},{right},{left_surround},{right_surround}]}}}}",
                self.generation.value()
            )
            .into_bytes(),
            Some(history) => {
                use std::fmt::Write as _;

                let mut history_hex = String::with_capacity(8 * 4 * 256);
                for word in history.samples_by_channel().iter().flatten() {
                    let _ = write!(history_hex, "{word:08x}");
                }
                format!(
                    "{{\"codec\":{{\"generation\":{}}},\"d0_overlap_history_f32_bits_hex\":\"{history_hex}\",\"previous_short\":{{\"i1_words\":[{left},{center},{right},{left_surround},{right_surround}]}}}}",
                    self.generation.value()
                )
                .into_bytes()
            }
        }
    }

    /// Returns immutable bytes and hashes for this root in the selected GTC owner slot.
    pub fn state_reference(&self) -> CodecOwnerStateReference {
        let canonical_bytes = self.canonical_state_bytes();
        let state_sha256 = Sha256::digest(&canonical_bytes).into();
        // The selected rate is immutable admission configuration; only the mutable codec state
        // participates in this owner's canonical GTC value.
        let cold_state = Self {
            generation: CodecOwnerGeneration(0),
            codec_rate: self.codec_rate,
            previous_short: [false; F07_FULLBAND_LANES],
            d0_overlap_history: self
                .d0_overlap_history
                .map(|_| Flat7xD0OverlapHistory::cold()),
        };
        let cold_sha256 = Sha256::digest(cold_state.canonical_state_bytes()).into();
        CodecOwnerStateReference {
            generation: self.generation,
            state_sha256,
            cold_sha256,
            canonical_bytes,
        }
    }

    /// Builds the unchanged codec owner receipt for a CALLBACK with no codec source stage.
    ///
    /// The caller supplies the shared parent transaction ID. Callback clocks 0 and 1 do not
    /// advance this source-owned root, so the snapshot is used for both sides of the receipt.
    pub fn gtc_unchanged_callback_receipt(
        &self,
        callback_index: FrontendCallbackIndex,
        transaction_id: CallbackTransactionId,
    ) -> Result<GtcOwnerReceipt, CodecOwnerStageError> {
        if source_for_callback(callback_index).is_some() {
            return Err(CodecOwnerStageError::SourceStageRequired);
        }
        let reference = self.state_reference();
        let snapshot = reference
            .gtc_snapshot()
            .map_err(CodecOwnerStageError::GtcReceipt)?;
        GtcOwnerReceipt::from_transition(snapshot, snapshot, transaction_id)
            .map_err(CodecOwnerStageError::GtcReceipt)
    }

    /// Stages the selected F12 state after a complete candidate has passed CRC and, for
    /// published sources, the matching F15 durable append receipt has been admitted.
    ///
    /// This returns a proposal only. The parent owns installation with all other source roots.
    pub fn stage_source(
        &self,
        accepted_frame: &AcceptedCodecFrame,
        current_short_flags: &CodecShortFlags,
        output_after: Option<&OutputSourceAfterProposal>,
    ) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
        self.stage_source_with_d0_overlap_history(
            accepted_frame,
            current_short_flags,
            output_after,
            None,
        )
    }

    /// Stages the source transition while carrying the optional D0 overlap-history replacement.
    pub fn stage_source_with_d0_overlap_history(
        &self,
        accepted_frame: &AcceptedCodecFrame,
        current_short_flags: &CodecShortFlags,
        output_after: Option<&OutputSourceAfterProposal>,
        d0_history_after: Option<&Flat7xD0OverlapHistory>,
    ) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
        if accepted_frame.codec_rate != self.codec_rate {
            return Err(CodecOwnerStageError::FrameProfileMismatch);
        }
        if self.d0_overlap_history.is_none() && d0_history_after.is_some() {
            return Err(CodecOwnerStageError::D0HistoryUnavailable);
        }
        validate_publication(accepted_frame, output_after)?;
        self.propose_after_source(accepted_frame, current_short_flags, d0_history_after)
    }

    /// Stages an independent stream frame using the integrity owner's completed AU evidence.
    pub fn stage_stream_source(
        &self,
        accepted_frame: &AcceptedCodecFrame,
        current_short_flags: &CodecShortFlags,
        integrity: &IntegrityF12SourceReceipts,
    ) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
        if self.codec_rate != accepted_frame.codec_rate || self.d0_overlap_history.is_some() {
            return Err(CodecOwnerStageError::FrameProfileMismatch);
        }
        self.validate_stream_frame(accepted_frame, integrity)?;
        self.propose_after_source(accepted_frame, current_short_flags, None)
    }

    /// Advances the two priming sources of a paired stream while retaining their D0 overlap.
    pub fn stage_suppressed_stream_pair(
        &self,
        accepted_frame: &AcceptedCodecFrame,
        current_short_flags: &CodecShortFlags,
        integrity: &IntegrityF12SourceReceipts,
        history: &Flat7xD0OverlapHistory,
    ) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
        if self.codec_rate != accepted_frame.codec_rate
            || self.d0_overlap_history.is_none()
            || accepted_frame.source_index.value() >= SUPPRESSED_SOURCE_COUNT
        {
            return Err(CodecOwnerStageError::FrameProfileMismatch);
        }
        self.validate_stream_frame(accepted_frame, integrity)?;
        self.propose_after_source(accepted_frame, current_short_flags, Some(history))
    }

    /// Advances a published pair only after both substreams and their embedded EMDF pass F15 checks.
    pub fn stage_stream_pair(
        &self,
        pair: &crate::publication::StreamPairFrames<'_>,
        flags: &CodecShortFlags,
        history: &Flat7xD0OverlapHistory,
    ) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
        if self.d0_overlap_history.is_none()
            || self.codec_rate != pair.target.d0().rate()
            || pair.generation.source_index().value() != self.generation.value()
        {
            return Err(CodecOwnerStageError::FrameProfileMismatch);
        }
        let frame = pair
            .accept()
            .map_err(|_| CodecOwnerStageError::SourceIdentityMismatch)?;
        let source = frame.source_index.value();
        if self.generation.value() != source
            || source.checked_sub(SUPPRESSED_SOURCE_COUNT)
                != pair
                    .metadata
                    .receipt()
                    .au_index()
                    .map(PublishedAuIndex::value)
        {
            return Err(CodecOwnerStageError::SourceIdentityMismatch);
        }
        let proposal = self.propose_after_source(&frame, flags, Some(history))?;
        if proposal.after_state().generation() != pair.generation.codec_owner_after_generation() {
            return Err(CodecOwnerStageError::GenerationMismatch);
        }
        Ok(proposal)
    }

    fn validate_stream_frame(
        &self,
        accepted_frame: &AcceptedCodecFrame,
        integrity: &IntegrityF12SourceReceipts,
    ) -> Result<(), CodecOwnerStageError> {
        let au = integrity.au();
        let dispatch = integrity.dispatch();
        let identity = au.identity();
        let source = accepted_frame.source_index;
        let published = source
            .value()
            .checked_sub(SUPPRESSED_SOURCE_COUNT)
            .map(PublishedAuIndex::new);
        if self.generation.value() != source.value()
            || identity != integrity.source().identity()
            || identity != dispatch.identity()
            || identity.attempt != accepted_frame.attempt_id.value()
            || identity.source_index != source
            || identity.au_index != published
            || au.published() != published.is_some()
            || au.crc_residual() != 0
            || au.frame_sha256().as_bytes() != accepted_frame.frame_sha256()
            || dispatch.frame_sha256() != au.frame_sha256()
            || dispatch.frame_bytes() != accepted_frame.frame_bytes as usize
        {
            return Err(CodecOwnerStageError::SourceIdentityMismatch);
        }
        Ok(())
    }

    fn propose_after_source(
        &self,
        accepted_frame: &AcceptedCodecFrame,
        current_short_flags: &CodecShortFlags,
        d0_history_after: Option<&Flat7xD0OverlapHistory>,
    ) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
        let next_generation = self
            .generation
            .0
            .checked_add(1)
            .ok_or(CodecOwnerStageError::GenerationOverflow)?;
        let after_state = Self {
            generation: CodecOwnerGeneration(next_generation),
            codec_rate: self.codec_rate,
            previous_short: current_short_flags[F07_BLOCKS_PER_FRAME - 1],
            d0_overlap_history: d0_history_after.copied().or(self.d0_overlap_history),
        };
        let before_state_sha256 = self.state_reference().state_sha256;

        Ok(CodecOwnerProposal {
            source_index: accepted_frame.source_index,
            frame_sha256: accepted_frame.frame_sha256,
            before_generation: self.generation,
            before_state_sha256,
            after_state,
        })
    }
}

/// Complete immutable state-ref material for one selected GTC Codec owner snapshot.
///
/// This is an owner snapshot only; it is not a GTC OwnerReceipt and carries no transaction ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodecOwnerStateReference {
    generation: CodecOwnerGeneration,
    state_sha256: [u8; 32],
    cold_sha256: [u8; 32],
    canonical_bytes: Vec<u8>,
}

impl CodecOwnerStateReference {
    pub const fn owner_id(&self) -> &'static str {
        CODEC_OWNER_ID
    }

    pub const fn generation(&self) -> CodecOwnerGeneration {
        self.generation
    }

    pub const fn state_ref(&self) -> &'static str {
        CODEC_STATE_REF
    }

    pub const fn state_sha256(&self) -> &[u8; 32] {
        &self.state_sha256
    }

    pub const fn cold_sha256(&self) -> &[u8; 32] {
        &self.cold_sha256
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }

    /// Adapts the existing canonical codec bytes to the registered GTC owner slot.
    pub fn gtc_snapshot(&self) -> Result<GtcOwnerStateSnapshot<'_>, GtcOwnerReceiptError> {
        GtcOwnerStateSnapshot::from_canonical_bytes(
            GtcOwnerId::Codec,
            self.generation.value(),
            self.cold_sha256,
            &self.canonical_bytes,
        )
    }
}

/// Proof that the selected F12 builder produced one complete, CRC-valid frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AcceptedCodecFrame {
    source_index: CodecSourceIndex,
    attempt_id: AttemptId,
    codec_rate: crate::profile::CodecRateProfile,
    frame_bytes: u32,
    frame_sha256: [u8; 32],
}

impl AcceptedCodecFrame {
    /// Binds the accepted candidate to its F12 source and full-frame bytes.
    pub fn from_candidate(
        candidate: &SelectedMainFrameCandidate,
    ) -> Result<Self, CodecOwnerStageError> {
        let identity = candidate.source_generation_identity();
        Self::from_complete_frame(
            identity.source_index(),
            identity.source_stage_key().attempt_id(),
            candidate.frame_bytes(),
            candidate.frame_size().bytes(),
        )
    }

    /// Binds an I0+D0 pair to the aggregate Flat7x AU extent and separate frame CRC checks.
    pub fn from_flat7x_pair(
        source_index: CodecSourceIndex,
        attempt_id: AttemptId,
        i0_frame: &[u8],
        d0_frame: &[u8],
        target: Flat7xI0D0TargetPlan,
    ) -> Result<Self, CodecOwnerStageError> {
        if !target.is_supported()
            || i0_frame.len() != usize::from(target.i0().frame_bytes())
            || d0_frame.len() != usize::from(target.d0().frame_bytes())
        {
            return Err(CodecOwnerStageError::IncompleteFrame);
        }
        if i0_frame.len() < 2
            || d0_frame.len() < 2
            || eac3_crc16(&i0_frame[2..]) != 0
            || eac3_crc16(&d0_frame[2..]) != 0
        {
            return Err(CodecOwnerStageError::FrameCrc);
        }
        let mut hasher = Sha256::new();
        hasher.update(i0_frame);
        hasher.update(d0_frame);
        Ok(Self {
            source_index,
            attempt_id,
            codec_rate: target.d0().rate(),
            frame_bytes: target.aggregate_frame_bytes(),
            frame_sha256: hasher.finalize().into(),
        })
    }

    fn from_complete_frame(
        source_index: CodecSourceIndex,
        attempt_id: AttemptId,
        frame: &[u8],
        expected_frame_bytes: usize,
    ) -> Result<Self, CodecOwnerStageError> {
        let frame_size = Eac3FrameSize::from_frame_bytes(frame.len())
            .filter(|size| size.bytes() == expected_frame_bytes)
            .ok_or(CodecOwnerStageError::IncompleteFrame)?;
        if frame.len() < 2 {
            return Err(CodecOwnerStageError::IncompleteFrame);
        }
        if eac3_crc16(&frame[2..]) != 0 {
            return Err(CodecOwnerStageError::FrameCrc);
        }
        Ok(Self {
            source_index,
            attempt_id,
            codec_rate: frame_size.codec_rate(),
            frame_bytes: u32::try_from(frame_size.bytes())
                .map_err(|_| CodecOwnerStageError::IncompleteFrame)?,
            frame_sha256: Sha256::digest(frame).into(),
        })
    }

    pub const fn source_index(&self) -> CodecSourceIndex {
        self.source_index
    }

    pub const fn attempt_id(&self) -> AttemptId {
        self.attempt_id
    }

    pub const fn frame_bytes(&self) -> u32 {
        self.frame_bytes
    }

    pub const fn codec_rate(&self) -> crate::profile::CodecRateProfile {
        self.codec_rate
    }

    pub const fn frame_sha256(&self) -> &[u8; 32] {
        &self.frame_sha256
    }
}

/// One source's staged codec-root value. No owner-local commit operation is provided.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CodecOwnerProposal {
    source_index: CodecSourceIndex,
    frame_sha256: [u8; 32],
    before_generation: CodecOwnerGeneration,
    before_state_sha256: [u8; 32],
    after_state: CodecOwnerRoot,
}

impl CodecOwnerProposal {
    pub const fn source_index(&self) -> CodecSourceIndex {
        self.source_index
    }

    pub const fn frame_sha256(&self) -> &[u8; 32] {
        &self.frame_sha256
    }

    pub const fn before_generation(&self) -> CodecOwnerGeneration {
        self.before_generation
    }

    pub const fn after_state(&self) -> &CodecOwnerRoot {
        &self.after_state
    }

    /// Builds an owner-level GTC receipt from the exact staged after-state.
    ///
    /// `before` and `transaction_id` are parent-supplied. This validates the proposal's before
    /// generation and canonical digest before describing its after-state; it does not install
    /// either value or grant top-level commit authority.
    pub fn gtc_receipt(
        &self,
        before: &CodecOwnerRoot,
        transaction_id: CallbackTransactionId,
    ) -> Result<GtcOwnerReceipt, CodecOwnerStageError> {
        let before_reference = before.state_reference();
        if before.generation != self.before_generation
            || before_reference.state_sha256 != self.before_state_sha256
        {
            return Err(CodecOwnerStageError::BeforeStateMismatch);
        }
        let expected_after_generation = before
            .generation
            .0
            .checked_add(1)
            .ok_or(CodecOwnerStageError::GenerationOverflow)?;
        if self.after_state.generation.0 != expected_after_generation {
            return Err(CodecOwnerStageError::GenerationMismatch);
        }
        let after_reference = self.after_state.state_reference();
        let before_snapshot = before_reference
            .gtc_snapshot()
            .map_err(CodecOwnerStageError::GtcReceipt)?;
        let after_snapshot = after_reference
            .gtc_snapshot()
            .map_err(CodecOwnerStageError::GtcReceipt)?;
        GtcOwnerReceipt::from_transition(before_snapshot, after_snapshot, transaction_id)
            .map_err(CodecOwnerStageError::GtcReceipt)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodecOwnerStageError {
    IncompleteFrame,
    FrameCrc,
    UnsupportedCodecRate,
    FrameProfileMismatch,
    MissingDurableAppend,
    UnexpectedDurableAppend,
    DurableAppendMismatch,
    D0HistoryUnavailable,
    SourceIdentityMismatch,
    SourceStageRequired,
    BeforeStateMismatch,
    GenerationMismatch,
    GenerationOverflow,
    GtcReceipt(GtcOwnerReceiptError),
}

fn validate_publication(
    accepted_frame: &AcceptedCodecFrame,
    output_after: Option<&OutputSourceAfterProposal>,
) -> Result<(), CodecOwnerStageError> {
    let source = accepted_frame.source_index.value();
    if source < SUPPRESSED_SOURCE_COUNT {
        return if output_after.is_none() {
            Ok(())
        } else {
            Err(CodecOwnerStageError::UnexpectedDurableAppend)
        };
    }

    let output_after = output_after.ok_or(CodecOwnerStageError::MissingDurableAppend)?;
    let au_index = source
        .checked_sub(SUPPRESSED_SOURCE_COUNT)
        .ok_or(CodecOwnerStageError::DurableAppendMismatch)?;
    let expected_offset = au_index
        .checked_mul(u64::from(accepted_frame.frame_bytes))
        .ok_or(CodecOwnerStageError::DurableAppendMismatch)?;
    let expected_au = PublishedAuIndex::new(au_index);
    let expected_next_source = source
        .checked_add(1)
        .ok_or(CodecOwnerStageError::DurableAppendMismatch)?;
    let expected_attempt = accepted_frame.attempt_id.value().to_string();
    let owner = output_after.after_owner();
    if owner.next_source_index().value() != expected_next_source
        || owner.configuration().attempt_id() != expected_attempt.as_str()
        || owner.configuration().frame_bytes() != accepted_frame.frame_bytes
    {
        return Err(CodecOwnerStageError::DurableAppendMismatch);
    }
    if let OutputSourceCommitReceipt::ProvisionalPair {
        au_index,
        offset,
        length,
        sha256,
    } = output_after.receipt()
    {
        return if owner.configuration().flat7x_target().is_some()
            && au_index == expected_au
            && offset == expected_offset
            && length == accepted_frame.frame_bytes
            && sha256 == accepted_frame.frame_sha256
        {
            Ok(())
        } else {
            Err(CodecOwnerStageError::DurableAppendMismatch)
        };
    }
    let receipt = output_after
        .durable_append_receipt()
        .ok_or(CodecOwnerStageError::MissingDurableAppend)?;
    if !matches!(output_after.receipt(), OutputSourceCommitReceipt::Published(commit) if commit.au_index() == expected_au)
        || receipt.attempt_id() != expected_attempt.as_str()
        || receipt.au_index() != expected_au
        || receipt.offset() != expected_offset
        || receipt.bytes_written() != accepted_frame.frame_bytes
        || receipt.readback_sha256() != &accepted_frame.frame_sha256
        || receipt.crc_residual() != 0
        || !receipt.file_fsync()
        || !receipt.durable()
    {
        return Err(CodecOwnerStageError::DurableAppendMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        AcceptedCodecFrame, CodecOwnerRoot, CodecOwnerStageError, CodecShortFlags,
        F07_BLOCKS_PER_FRAME, F07_FULLBAND_LANES, FRAME_BYTES,
    };
    use crate::{
        publication::{
            OutputConfiguration, OutputOwner, OutputSourceAfterProposal, OutputSourceIdentity,
            OutputSourceProposal,
        },
        timeline::{CodecSourceIndex, FrontendCallbackIndex, JocDispatchIndex, PublishedAuIndex},
        transaction::{AttemptId, CallbackTransactionId, GtcOwnerId},
    };
    use sha2::{Digest, Sha256};

    const OUTPUT_PROVIDER: &[u8] =
        include_bytes!("../../tests/fixtures/output_owner/synthetic-output-provider.json");
    const TEST_ATTEMPT: AttemptId = AttemptId::new(3);

    fn complete_frame(source: u64, bytes: &[u8]) -> AcceptedCodecFrame {
        AcceptedCodecFrame::from_complete_frame(
            CodecSourceIndex::new(source),
            TEST_ATTEMPT,
            bytes,
            bytes.len(),
        )
        .expect("self-authored complete frame with valid CRC")
    }

    fn complete_frame_for_attempt(
        source: u64,
        attempt: AttemptId,
        bytes: &[u8],
    ) -> AcceptedCodecFrame {
        AcceptedCodecFrame::from_complete_frame(
            CodecSourceIndex::new(source),
            attempt,
            bytes,
            bytes.len(),
        )
        .expect("self-authored complete frame with valid CRC")
    }

    fn output_identity(source: u64) -> OutputSourceIdentity {
        OutputSourceIdentity::new(
            CodecSourceIndex::new(source),
            JocDispatchIndex::new(source + 1),
            source.checked_sub(2).map(PublishedAuIndex::new),
        )
    }

    fn output_after_for_source_two(frame: &[u8]) -> OutputSourceAfterProposal {
        output_after_for_source_two_attempt(frame, TEST_ATTEMPT)
    }

    fn output_after_for_source_two_attempt(
        frame: &[u8],
        attempt: AttemptId,
    ) -> OutputSourceAfterProposal {
        let configuration = OutputConfiguration::from_provider_json(
            OUTPUT_PROVIDER,
            4_608,
            &attempt.value().to_string(),
            "selected.ec3",
        )
        .expect("synthetic output provider");
        let mut output = OutputOwner::cold(configuration);
        let frame_sha256: [u8; 32] = Sha256::digest(frame).into();

        for source in 0..2 {
            let proposal = output
                .prepare_source(output_identity(source), frame, &frame_sha256)
                .expect("suppressed sources still require the complete frame");
            let OutputSourceProposal::Suppressed(proposal) = proposal else {
                panic!("source {source} must be suppressed")
            };
            output = proposal.into_after().into_after_owner();
        }

        let proposal = output
            .prepare_source(output_identity(2), frame, &frame_sha256)
            .expect("published source append proposal");
        let OutputSourceProposal::Append(proposal) = proposal else {
            panic!("source 2 must append")
        };
        let receipt = proposal
            .synthetic_durable_append_receipt(vec![FRAME_BYTES as u64], frame_sha256, 0)
            .expect("synthetic test receipt for the exact frame");
        proposal
            .complete(receipt)
            .expect("matching output proposal")
    }

    fn all_long_flags() -> CodecShortFlags {
        [[false; F07_FULLBAND_LANES]; F07_BLOCKS_PER_FRAME]
    }

    #[test]
    fn cold_state_reference_matches_the_washed_canonical_owner_value() {
        let reference = CodecOwnerRoot::cold().state_reference();
        assert_eq!(reference.owner_id(), "codec");
        assert_eq!(reference.state_ref(), "owners.codec");
        assert_eq!(reference.generation().value(), 0);
        assert_eq!(
            reference.canonical_bytes(),
            br#"{"codec":{"generation":0},"previous_short":{"i1_words":[0,0,0,0,0]}}"#
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(reference.canonical_bytes())),
            "f039d91adab362b63a9913eea116dc5ce38c8b77bf7d94c32352184a24594a55"
        );
        assert_eq!(reference.state_sha256(), reference.cold_sha256());

        let snapshot = reference
            .gtc_snapshot()
            .expect("canonical codec bytes adapt to the registered GTC owner");
        assert_eq!(snapshot.owner_id(), GtcOwnerId::Codec);
        assert_eq!(snapshot.state_ref().as_str(), "owners.codec");
        assert_eq!(snapshot.generation(), reference.generation().value());
        assert_eq!(snapshot.state_sha256(), *reference.state_sha256());
        assert_eq!(snapshot.cold_sha256(), *reference.cold_sha256());
        assert_eq!(snapshot.canonical_bytes(), reference.canonical_bytes());
    }

    #[test]
    fn callbacks_zero_and_one_emit_unchanged_codec_owner_receipts() {
        let root = CodecOwnerRoot::cold();

        for callback_index in [0, 1] {
            let transaction_id =
                CallbackTransactionId::new(&format!("codec-callback-{callback_index}"))
                    .expect("callback transaction identity is nonempty");
            let receipt = root
                .gtc_unchanged_callback_receipt(
                    FrontendCallbackIndex::new(callback_index),
                    transaction_id.clone(),
                )
                .expect("the two priming callbacks have no codec source stage");

            assert_eq!(receipt.owner_id(), GtcOwnerId::Codec);
            assert_eq!(receipt.before_generation(), 0);
            assert_eq!(receipt.after_generation(), 0);
            assert_eq!(receipt.before_sha256(), receipt.after_sha256());
            assert!(!receipt.changed());
            assert_eq!(receipt.commit_count(), 0);
            assert_eq!(receipt.transaction_id(), &transaction_id);
        }

        assert_eq!(
            root.gtc_unchanged_callback_receipt(
                FrontendCallbackIndex::new(2),
                CallbackTransactionId::new("codec-callback-2").unwrap(),
            ),
            Err(CodecOwnerStageError::SourceStageRequired)
        );
    }

    #[test]
    fn staged_source_receipt_binds_parent_transaction_and_exact_codec_after_state() {
        let before = CodecOwnerRoot::cold();
        let mut flags = all_long_flags();
        flags[F07_BLOCKS_PER_FRAME - 1] = [true, false, true, false, true];
        let accepted = complete_frame(0, &[0; FRAME_BYTES]);
        let proposal = before
            .stage_source(&accepted, &flags, None)
            .expect("suppressed source stages a complete codec after-state");
        let transaction_id = CallbackTransactionId::new("codec-source-zero-transaction")
            .expect("callback transaction identity is nonempty");

        let receipt = proposal
            .gtc_receipt(&before, transaction_id.clone())
            .expect("codec proposal adapts to its exact GTC before/after snapshots");
        let after_reference = proposal.after_state().state_reference();

        assert_eq!(receipt.owner_id(), GtcOwnerId::Codec);
        assert_eq!(receipt.before_generation(), before.generation().value());
        assert_eq!(
            receipt.after_generation(),
            after_reference.generation().value()
        );
        assert_eq!(receipt.after_sha256(), *after_reference.state_sha256());
        assert!(receipt.changed());
        assert_eq!(receipt.commit_count(), 1);
        assert_eq!(receipt.transaction_id(), &transaction_id);
        assert_eq!(
            proposal.after_state().previous_short(),
            &[true, false, true, false, true]
        );
        assert_eq!(before, CodecOwnerRoot::cold());
    }

    #[test]
    fn source_proposal_from_another_codec_before_state_is_rejected() {
        let cold = CodecOwnerRoot::cold();
        let accepted = complete_frame(0, &[0; FRAME_BYTES]);
        let mut flags_a = all_long_flags();
        flags_a[F07_BLOCKS_PER_FRAME - 1] = [true, false, false, false, false];
        let mut flags_b = all_long_flags();
        flags_b[F07_BLOCKS_PER_FRAME - 1] = [false, true, false, false, false];
        let root_a = *cold
            .stage_source(&accepted, &flags_a, None)
            .unwrap()
            .after_state();
        let root_b = *cold
            .stage_source(&accepted, &flags_b, None)
            .unwrap()
            .after_state();
        assert_eq!(root_a.generation(), root_b.generation());
        assert_ne!(
            root_a.state_reference().state_sha256(),
            root_b.state_reference().state_sha256()
        );
        let source_one = complete_frame(1, &[0; FRAME_BYTES]);
        let proposal = root_a
            .stage_source(&source_one, &all_long_flags(), None)
            .expect("source proposal stages from root A");

        assert_eq!(
            proposal.gtc_receipt(
                &root_b,
                CallbackTransactionId::new("codec-source-one-transaction").unwrap(),
            ),
            Err(CodecOwnerStageError::BeforeStateMismatch)
        );
    }

    #[test]
    fn accepted_source_state_reference_contains_full_after_bytes_and_keeps_cold_hash() {
        let mut flags = all_long_flags();
        flags[F07_BLOCKS_PER_FRAME - 1] = [true, false, true, false, true];
        let frame = complete_frame(0, &[0; FRAME_BYTES]);
        let proposal = CodecOwnerRoot::cold()
            .stage_source(&frame, &flags, None)
            .expect("complete suppressed source stages its codec after-state");
        let reference = proposal.after_state().state_reference();

        assert_eq!(reference.generation().value(), 1);
        assert_eq!(
            reference.canonical_bytes(),
            br#"{"codec":{"generation":1},"previous_short":{"i1_words":[1,0,1,0,1]}}"#
        );
        let cold_reference = CodecOwnerRoot::cold().state_reference();
        assert_eq!(reference.cold_sha256(), cold_reference.state_sha256());
        assert_ne!(reference.state_sha256(), reference.cold_sha256());
        assert_eq!(proposal.after_state().generation().value(), 1);
    }

    #[test]
    fn cold_and_reset_contain_only_codec_generation_and_five_previous_short_flags() {
        let cold = CodecOwnerRoot::cold();
        assert_eq!(cold.generation().value(), 0);
        assert_eq!(cold.previous_short(), &[false; F07_FULLBAND_LANES]);

        let mut warm = cold;
        let flags = complete_frame(0, &[0; FRAME_BYTES]);
        let proposal = warm
            .stage_source(&flags, &all_long_flags(), None)
            .expect("suppressed frame stages without an AU append");
        warm = *proposal.after_state();
        assert_eq!(warm.generation().value(), 1);
        warm.reset();
        assert_eq!(warm, cold);
    }

    #[test]
    fn suppressed_sources_require_complete_crc_valid_frame_and_stage_last_block_flags() {
        let root = CodecOwnerRoot::cold();
        let frame0 = complete_frame(0, &[0; FRAME_BYTES]);
        let source0 = root
            .stage_source(&frame0, &all_long_flags(), None)
            .expect("source 0 builds a complete suppressed frame");
        assert_eq!(root, CodecOwnerRoot::cold());
        assert_eq!(source0.source_index(), CodecSourceIndex::new(0));
        assert_eq!(source0.after_state().generation().value(), 1);

        let mut flags = all_long_flags();
        flags[5] = [true, false, true, false, true];
        let frame1 = complete_frame(1, &[0; FRAME_BYTES]);
        let source1 = source0
            .after_state()
            .stage_source(&frame1, &flags, None)
            .expect("source 1 stages the complete six-block plan");
        assert_eq!(
            source1.after_state().previous_short(),
            &[true, false, true, false, true]
        );
        assert_eq!(source1.after_state().generation().value(), 2);
    }

    #[test]
    fn frame_acceptance_rejects_incomplete_or_crc_invalid_bytes() {
        assert_eq!(
            AcceptedCodecFrame::from_complete_frame(
                CodecSourceIndex::new(0),
                TEST_ATTEMPT,
                &[0; FRAME_BYTES - 1],
                FRAME_BYTES,
            ),
            Err(CodecOwnerStageError::IncompleteFrame)
        );
        let mut invalid = [0; FRAME_BYTES];
        invalid[2] = 1;
        assert_eq!(
            AcceptedCodecFrame::from_complete_frame(
                CodecSourceIndex::new(0),
                TEST_ATTEMPT,
                &invalid,
                FRAME_BYTES,
            ),
            Err(CodecOwnerStageError::FrameCrc)
        );
    }

    #[test]
    fn published_source_requires_a_matching_f15_durable_append_receipt() {
        let frame = [0; FRAME_BYTES];
        let accepted = complete_frame(2, &frame);
        let root = CodecOwnerRoot::cold();
        assert_eq!(
            root.stage_source(&accepted, &all_long_flags(), None),
            Err(CodecOwnerStageError::MissingDurableAppend)
        );
        assert_eq!(root, CodecOwnerRoot::cold());

        let output_after = output_after_for_source_two(&frame);
        let proposal = root
            .stage_source(&accepted, &all_long_flags(), Some(&output_after))
            .expect("matching F15 append-after proposal admits the codec proposal");
        assert_eq!(proposal.after_state().generation().value(), 1);
        assert_eq!(
            proposal.after_state().previous_short(),
            &[false; F07_FULLBAND_LANES]
        );

        let wrong_source = complete_frame(3, &frame);
        assert_eq!(
            root.stage_source(&wrong_source, &all_long_flags(), Some(&output_after)),
            Err(CodecOwnerStageError::DurableAppendMismatch)
        );
    }

    #[test]
    fn published_source_requires_the_same_attempt_as_the_f15_after_owner() {
        let frame = [0; FRAME_BYTES];
        let accepted = complete_frame_for_attempt(2, AttemptId::new(3), &frame);
        let output_after = output_after_for_source_two_attempt(&frame, AttemptId::new(4));

        assert_eq!(
            CodecOwnerRoot::cold().stage_source(&accepted, &all_long_flags(), Some(&output_after)),
            Err(CodecOwnerStageError::DurableAppendMismatch)
        );
    }

    #[test]
    fn published_source_requires_the_same_frame_bytes_as_the_f15_after_owner() {
        let written_frame = [0; FRAME_BYTES];
        let different_frame = {
            let mut bytes = [0; FRAME_BYTES];
            bytes[0] = 1;
            bytes
        };
        let output_after = output_after_for_source_two(&written_frame);
        let accepted = complete_frame(2, &different_frame);

        assert_eq!(
            CodecOwnerRoot::cold().stage_source(&accepted, &all_long_flags(), Some(&output_after)),
            Err(CodecOwnerStageError::DurableAppendMismatch)
        );
    }

    #[test]
    fn suppressed_sources_reject_a_published_append_receipt() {
        let frame = [0; FRAME_BYTES];
        let output_after = output_after_for_source_two(&frame);
        let accepted = complete_frame(0, &frame);
        assert_eq!(
            CodecOwnerRoot::cold().stage_source(&accepted, &all_long_flags(), Some(&output_after)),
            Err(CodecOwnerStageError::UnexpectedDurableAppend)
        );
    }
}
