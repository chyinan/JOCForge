// pattern: Functional Core
//! Immutable Flat7x elementary-stream staging proposal; final exposure is outside this contract.

use super::Flat7xAuFinalizeProposal;
use crate::{
    codec::elementary_stream_composer::{
        Flat7xElementaryStreamExtent, measure_flat7x_elementary_stream,
    },
    profile::Flat7xI0D0TargetPlan,
};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xElementaryStreamStageProposalError {
    UnsupportedTargetContext,
    FinalizeProductionCapabilityUnexpected,
    ExtentMismatch,
    FinalizeLedgerMismatch { au_index: u32 },
    AccessUnitLedgerHashMismatch { au_index: u32 },
    StageReceiptAttemptMismatch,
    StageReceiptOwnerGenerationMismatch,
    StageReceiptExtentMismatch,
    StageReceiptDurabilityMissing,
    StageReceiptReadbackHashMismatch,
}

/// Sequentially checks a file against the terminal I0/D0 ledger, one complete AU at a time.
pub struct Flat7xStreamVerifier<'a> {
    target: Flat7xI0D0TargetPlan,
    finalize: &'a Flat7xAuFinalizeProposal,
    next_au: usize,
    hash: Sha256,
}

fn stream_byte_length(
    target: Flat7xI0D0TargetPlan,
    count: u64,
) -> Result<u64, Flat7xElementaryStreamStageProposalError> {
    if !target.is_supported() {
        return Err(Flat7xElementaryStreamStageProposalError::UnsupportedTargetContext);
    }
    if count == 0 {
        return Err(Flat7xElementaryStreamStageProposalError::ExtentMismatch);
    }
    count
        .checked_mul(u64::from(target.aggregate_frame_bytes()))
        .ok_or(Flat7xElementaryStreamStageProposalError::ExtentMismatch)
}

impl<'a> Flat7xStreamVerifier<'a> {
    pub fn new(
        target: Flat7xI0D0TargetPlan,
        finalize_proposal: &'a Flat7xAuFinalizeProposal,
    ) -> Result<Self, Flat7xElementaryStreamStageProposalError> {
        let count = finalize_proposal.expected_access_units();
        if stream_byte_length(target, count)? != finalize_proposal.durable_length()
            || u64::try_from(finalize_proposal.ledger().len()).ok() != Some(count)
        {
            return Err(Flat7xElementaryStreamStageProposalError::ExtentMismatch);
        }
        if finalize_proposal.production_allowed() {
            return Err(
                Flat7xElementaryStreamStageProposalError::FinalizeProductionCapabilityUnexpected,
            );
        }
        Ok(Self {
            target,
            finalize: finalize_proposal,
            next_au: 0,
            hash: Sha256::new(),
        })
    }
    pub fn au_bytes(&self) -> usize {
        self.target.aggregate_frame_bytes() as usize
    }
    pub const fn byte_length(&self) -> u64 {
        self.finalize.durable_length()
    }
    pub fn attempt_id(&self) -> &str {
        self.finalize.attempt_id()
    }
    pub const fn owner_generation(&self) -> u64 {
        self.finalize.owner_generation()
    }

    pub fn accept_access_unit(
        &mut self,
        bytes: &[u8],
    ) -> Result<(), Flat7xElementaryStreamStageProposalError> {
        let entry = self
            .finalize
            .ledger()
            .get(self.next_au)
            .ok_or(Flat7xElementaryStreamStageProposalError::ExtentMismatch)?;
        let au_index = u32::try_from(self.next_au)
            .map_err(|_| Flat7xElementaryStreamStageProposalError::ExtentMismatch)?;
        let expected_au = u64::from(au_index);
        let frame_bytes = self.target.aggregate_frame_bytes();
        let frames = (
            self.target.i0().frame_bytes(),
            self.target.d0().frame_bytes(),
        );
        if bytes.len() != self.au_bytes()
            || entry.au_index().value() != expected_au
            || entry.offset() != expected_au * u64::from(frame_bytes)
            || entry.length() != frame_bytes
            || entry.frame_lengths() != frames
            || entry.metadata_identity().2 != entry.au_index()
            || entry.frame_crc_residuals() != (0, 0)
        {
            return Err(
                Flat7xElementaryStreamStageProposalError::FinalizeLedgerMismatch { au_index },
            );
        }
        let (i0, d0) = bytes.split_at(usize::from(frames.0));
        let (i0_hash, d0_hash) = entry.frame_sha256();
        let independent: [u8; 32] = Sha256::digest(i0).into();
        let dependent: [u8; 32] = Sha256::digest(d0).into();
        let aggregate: [u8; 32] = Sha256::digest(bytes).into();
        if &independent != i0_hash || &dependent != d0_hash || &aggregate != entry.au_sha256() {
            return Err(
                Flat7xElementaryStreamStageProposalError::AccessUnitLedgerHashMismatch { au_index },
            );
        }
        self.hash.update(bytes);
        self.next_au += 1;
        Ok(())
    }

    /// Finishes only when every ledger entry and the complete durable readback agree.
    pub fn finish_file_stage(
        self,
        written: u64,
        readback_sha256: [u8; 32],
        file_flush_completed: bool,
        file_sync_completed: bool,
    ) -> Result<Flat7xFileStageReceipt<'a>, Flat7xElementaryStreamStageProposalError> {
        if written != self.byte_length() || self.next_au != self.finalize.ledger().len() {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptExtentMismatch);
        }
        if !file_flush_completed || !file_sync_completed {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptDurabilityMissing);
        }
        let expected: [u8; 32] = self.hash.finalize().into();
        if readback_sha256 != expected {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptReadbackHashMismatch);
        }
        Ok(Flat7xFileStageReceipt {
            finalize: self.finalize,
            readback_sha256,
        })
    }
}

/// Native file staging receipt for the exact programme attempt and terminal ledger generation.
pub struct Flat7xFileStageReceipt<'a> {
    finalize: &'a Flat7xAuFinalizeProposal,
    readback_sha256: [u8; 32],
}

impl Flat7xFileStageReceipt<'_> {
    pub fn attempt_id(&self) -> &str {
        self.finalize.attempt_id()
    }
    pub const fn owner_generation(&self) -> u64 {
        self.finalize.owner_generation()
    }
    pub const fn bytes_written(&self) -> u64 {
        self.finalize.durable_length()
    }
    pub const fn readback_sha256(&self) -> &[u8; 32] {
        &self.readback_sha256
    }
    pub const fn file_sync_completed(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod file_extent_tests {
    use super::*;
    #[test]
    fn native_file_extent_spans_structural_bit_and_byte_counter_limits() {
        let target = Flat7xI0D0TargetPlan::approved_contract();
        let bytes = u64::from(target.aggregate_frame_bytes());
        for threshold in [u64::from(u32::MAX) / 8, u64::from(u32::MAX)] {
            let below = threshold / bytes;
            assert_eq!(stream_byte_length(target, below).unwrap(), below * bytes);
            assert_eq!(
                stream_byte_length(target, below + 1).unwrap(),
                (below + 1) * bytes
            );
            assert!((below + 1) * bytes > threshold);
        }
        assert!(stream_byte_length(target, u64::MAX).is_err());
    }
}

#[must_use]
pub struct Flat7xElementaryStreamStageProposal<'bytes, 'finalize> {
    target: Flat7xI0D0TargetPlan,
    stream_bytes: &'bytes [u8],
    extent: Flat7xElementaryStreamExtent,
    verified_sha256: [u8; 32],
    finalize_proposal: &'finalize Flat7xAuFinalizeProposal,
}

impl std::fmt::Debug for Flat7xElementaryStreamStageProposal<'_, '_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Flat7xElementaryStreamStageProposal")
            .field("extent", &self.extent)
            .field("stream_byte_length", &self.stream_bytes.len())
            .field("production_allowed", &false)
            .finish()
    }
}

impl<'bytes, 'finalize> Flat7xElementaryStreamStageProposal<'bytes, 'finalize> {
    pub fn new(
        target: Flat7xI0D0TargetPlan,
        stream_bytes: &'bytes [u8],
        finalize_proposal: &'finalize Flat7xAuFinalizeProposal,
    ) -> Result<Self, Flat7xElementaryStreamStageProposalError> {
        let mut verifier = Flat7xStreamVerifier::new(target, finalize_proposal)?;
        if u64::try_from(stream_bytes.len()).ok() != Some(verifier.byte_length()) {
            return Err(Flat7xElementaryStreamStageProposalError::ExtentMismatch);
        }
        let extent = measure_flat7x_elementary_stream(target, finalize_proposal.ledger().len())
            .map_err(|_| Flat7xElementaryStreamStageProposalError::ExtentMismatch)?;
        for au in stream_bytes.chunks(verifier.au_bytes()) {
            verifier.accept_access_unit(au)?;
        }

        Ok(Self {
            target,
            stream_bytes,
            extent,
            verified_sha256: verifier.hash.finalize().into(),
            finalize_proposal,
        })
    }

    pub const fn target(&self) -> Flat7xI0D0TargetPlan {
        self.target
    }

    pub const fn extent(&self) -> Flat7xElementaryStreamExtent {
        self.extent
    }

    pub const fn stream_bytes(&self) -> &'bytes [u8] {
        self.stream_bytes
    }

    pub fn finalize_proposal(&self) -> &'finalize Flat7xAuFinalizeProposal {
        self.finalize_proposal
    }

    pub fn attempt_id(&self) -> &str {
        self.finalize_proposal.attempt_id()
    }

    pub const fn owner_generation(&self) -> u64 {
        self.finalize_proposal.owner_generation()
    }

    pub const fn production_allowed(&self) -> bool {
        false
    }

    pub fn complete(
        self,
        receipt: Flat7xElementaryStreamStageReceiptCandidate,
    ) -> Result<
        Flat7xElementaryStreamStageAfterProposal<'finalize>,
        Flat7xElementaryStreamStageProposalError,
    > {
        if receipt.attempt_id != self.finalize_proposal.attempt_id() {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptAttemptMismatch);
        }
        if receipt.owner_generation != self.finalize_proposal.owner_generation() {
            return Err(
                Flat7xElementaryStreamStageProposalError::StageReceiptOwnerGenerationMismatch,
            );
        }
        if receipt.extent != self.extent
            || receipt.bytes_written != self.extent.byte_length()
            || receipt.write_call_count == 0
        {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptExtentMismatch);
        }
        if !receipt.file_flush_completed || !receipt.file_sync_completed {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptDurabilityMissing);
        }
        if receipt.readback_sha256 != self.verified_sha256 {
            return Err(Flat7xElementaryStreamStageProposalError::StageReceiptReadbackHashMismatch);
        }

        Ok(Flat7xElementaryStreamStageAfterProposal {
            finalize_proposal: self.finalize_proposal,
            receipt,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xElementaryStreamStageReceiptCandidate {
    attempt_id: String,
    owner_generation: u64,
    extent: Flat7xElementaryStreamExtent,
    bytes_written: u32,
    write_call_count: u32,
    readback_sha256: [u8; 32],
    file_flush_completed: bool,
    file_sync_completed: bool,
}

impl Flat7xElementaryStreamStageReceiptCandidate {
    pub fn new(
        proposal: &Flat7xElementaryStreamStageProposal<'_, '_>,
        bytes_written: u32,
        write_call_count: u32,
        readback_sha256: [u8; 32],
        file_flush_completed: bool,
        file_sync_completed: bool,
    ) -> Self {
        Self {
            attempt_id: proposal.attempt_id().to_owned(),
            owner_generation: proposal.owner_generation(),
            extent: proposal.extent(),
            bytes_written,
            write_call_count,
            readback_sha256,
            file_flush_completed,
            file_sync_completed,
        }
    }

    pub fn attempt_id(&self) -> &str {
        &self.attempt_id
    }

    pub const fn owner_generation(&self) -> u64 {
        self.owner_generation
    }

    pub const fn extent(&self) -> Flat7xElementaryStreamExtent {
        self.extent
    }

    pub const fn bytes_written(&self) -> u32 {
        self.bytes_written
    }

    pub const fn write_call_count(&self) -> u32 {
        self.write_call_count
    }

    pub const fn readback_sha256(&self) -> &[u8; 32] {
        &self.readback_sha256
    }

    pub const fn file_flush_completed(&self) -> bool {
        self.file_flush_completed
    }

    pub const fn file_sync_completed(&self) -> bool {
        self.file_sync_completed
    }
}

#[must_use]
pub struct Flat7xElementaryStreamStageAfterProposal<'finalize> {
    finalize_proposal: &'finalize Flat7xAuFinalizeProposal,
    receipt: Flat7xElementaryStreamStageReceiptCandidate,
}

impl std::fmt::Debug for Flat7xElementaryStreamStageAfterProposal<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Flat7xElementaryStreamStageAfterProposal")
            .field("attempt_id", &self.finalize_proposal.attempt_id())
            .field(
                "owner_generation",
                &self.finalize_proposal.owner_generation(),
            )
            .field("extent", &self.receipt.extent())
            .field("production_allowed", &false)
            .finish()
    }
}

impl Flat7xElementaryStreamStageAfterProposal<'_> {
    pub fn finalize_proposal(&self) -> &Flat7xAuFinalizeProposal {
        self.finalize_proposal
    }

    pub const fn receipt(&self) -> &Flat7xElementaryStreamStageReceiptCandidate {
        &self.receipt
    }

    pub const fn production_allowed(&self) -> bool {
        false
    }

    pub const fn final_exposure_allowed(&self) -> bool {
        false
    }
}
