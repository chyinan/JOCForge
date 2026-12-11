// pattern: Imperative Shell
//! Attempt-scoped staging that keeps the product inside the calling isolate.
//!
//! A browser isolate has no directory to stage into. This adapter runs the same append protocol
//! as the atomic file adapter - proposal identity, exact length accounting, exact readback, frame
//! digest and CRC residual, then the guarded receipt issuer - against one owned byte buffer, so
//! the frames and the receipts the F15 owner roots receive are the ones the file adapter would
//! have produced. There is no separate device to flush and no namespace to rename: the buffer is
//! the publication target, and the terminal hand-off moves the complete buffer to the caller in
//! one step, so no partial product is ever visible.

use jocforge_domain::{
    integrity::crc16::eac3_crc16,
    publication::{
        OutputAppendProposal, OutputConfiguration, OutputDurableAppendReceipt,
        OutputFinalExposureReceipt, OutputFinalizeProposal,
    },
};

use super::{
    OutputIoError, OutputIoFailure, OutputIoPhase, SessionState, is_single_component, sha256,
};

/// Attempt-scoped product assembly without a filesystem.
#[derive(Debug)]
pub struct MemoryOutputStaging {
    staging_name: String,
    product_name: String,
    attempt_id: String,
    bytes: Vec<u8>,
    state: SessionState,
    diagnostic_first_failure: Option<&'static str>,
}

impl MemoryOutputStaging {
    /// Accepts one attempt-scoped configuration without opening anything.
    pub fn create(configuration: &OutputConfiguration) -> Result<Self, OutputIoError> {
        if !is_single_component(configuration.staging_name())
            || !is_single_component(configuration.intent_name())
            || !is_single_component(configuration.product_name())
        {
            return Err(OutputIoError::new(
                OutputIoPhase::Setup,
                OutputIoFailure::InvalidName,
            ));
        }
        Ok(Self {
            staging_name: configuration.staging_name().to_owned(),
            product_name: configuration.product_name().to_owned(),
            attempt_id: configuration.attempt_id().to_owned(),
            bytes: Vec::new(),
            state: SessionState::Open,
            diagnostic_first_failure: None,
        })
    }

    /// Appends one exact source proposal and returns the same receipt the file adapter mints.
    pub fn append(
        &mut self,
        proposal: &OutputAppendProposal,
    ) -> Result<OutputDurableAppendReceipt, OutputIoError> {
        match self.state {
            SessionState::Abandoned => {
                return Err(OutputIoError::new(
                    OutputIoPhase::AppendPreflight,
                    OutputIoFailure::SessionAbandoned,
                ));
            }
            SessionState::Finalized => {
                return Err(OutputIoError::new(
                    OutputIoPhase::AppendPreflight,
                    OutputIoFailure::SessionFinalized,
                ));
            }
            SessionState::ExposureUncertain(_) | SessionState::Open => {}
        }
        let result = self.append_inner(proposal);
        if result.is_err() {
            self.record_first_failure("single append rejected");
            self.abandon_because("abandon-site-1");
        }
        result
    }

    #[allow(unsafe_code)]
    fn append_inner(
        &mut self,
        proposal: &OutputAppendProposal,
    ) -> Result<OutputDurableAppendReceipt, OutputIoError> {
        if proposal.attempt_id() != self.attempt_id || proposal.staging_name() != self.staging_name
        {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendPreflight,
                OutputIoFailure::ProposalIdentity,
            ));
        }
        let initial_length = self.bytes.len();
        if u64::try_from(initial_length).ok() != Some(proposal.expected_offset()) {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendPreflight,
                OutputIoFailure::StagingLength,
            ));
        }
        let frame_bytes = proposal.frame_bytes();
        let frame_length = u64::try_from(frame_bytes.len()).map_err(|_| {
            OutputIoError::new(OutputIoPhase::AppendWrite, OutputIoFailure::WriteOverrun)
        })?;
        if frame_length == 0 {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendWrite,
                OutputIoFailure::ZeroProgress,
            ));
        }
        self.bytes.extend_from_slice(frame_bytes);
        if self.bytes.len() != initial_length + frame_bytes.len() {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendReadback,
                OutputIoFailure::StagingLength,
            ));
        }

        let readback = &self.bytes[initial_length..];
        if readback != frame_bytes || sha256(readback) != *proposal.frame_sha256() {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendReadback,
                OutputIoFailure::ReadbackMismatch,
            ));
        }
        let crc_residual = eac3_crc16(&readback[2..]);
        if crc_residual != 0 {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendReadback,
                OutputIoFailure::CrcMismatch,
            ));
        }

        // SAFETY: this exact proposal was written at its declared offset into the owned buffer;
        // the resulting length, exact readback, frame hash and CRC residual were all checked on
        // that same buffer. The buffer never leaves this isolate, so the write is complete before
        // the receipt is minted.
        unsafe { proposal.record_durable_io_success(vec![frame_length], sha256(readback), 0) }
            .map_err(|_| {
                OutputIoError::new(
                    OutputIoPhase::AppendReadback,
                    OutputIoFailure::DurableReceipt,
                )
            })
    }

    /// Appends one complete Flat7x I0+D0 pair into the owned buffer.
    ///
    /// Attempt and session state are checked exactly as the file adapter does, then the shared
    /// memory append helper writes at the ledger offset, verifies the extent, reads the bytes
    /// back and mints the pair receipt.
    pub fn append_flat7x_au<'a>(
        &mut self,
        proposal: jocforge_domain::publication::Flat7xAuAppendProposal<'a>,
    ) -> Result<
        jocforge_domain::publication::Flat7xAuOutputAfterProposal<'a>,
        super::Flat7xAtomicAppendFailure,
    > {
        match self.state {
            SessionState::Open => {}
            SessionState::Abandoned => {
                return Err(super::Flat7xAtomicAppendFailure::SessionAbandoned(
                    proposal.retire_staging_failure(),
                ));
            }
            SessionState::ExposureUncertain(_) => {
                return Err(super::Flat7xAtomicAppendFailure::ExposureUncertain(
                    proposal.retire_staging_failure(),
                ));
            }
            SessionState::Finalized => {
                return Err(super::Flat7xAtomicAppendFailure::SessionFinalized(
                    proposal.retire_staging_failure(),
                ));
            }
        }
        if proposal.attempt_id() != self.attempt_id {
            self.abandon_because("flat7x-attempt-mismatch");
            return Err(super::Flat7xAtomicAppendFailure::AttemptMismatch(
                proposal.retire_staging_failure(),
            ));
        }
        let mut sink = std::io::Cursor::new(std::mem::take(&mut self.bytes));
        let result = crate::flat7x_au_append::append_flat7x_au_to_memory(&mut sink, proposal)
            .map_err(super::Flat7xAtomicAppendFailure::Append);
        self.bytes = sink.into_inner();
        if let Err(error) = &result {
            let tag = match error {
                super::Flat7xAtomicAppendFailure::Append(io_failure) => io_failure.kind(),
                _ => "pair-state-other",
            };
            self.abandon_because(tag);
        }
        result
    }
    /// Accepts the terminal F15 proposal and returns the terminal receipt for the buffer.
    pub fn finalize(
        &mut self,
        proposal: &OutputFinalizeProposal,
    ) -> Result<OutputFinalExposureReceipt, OutputIoError> {
        match self.state {
            SessionState::Abandoned => {
                return Err(OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::SessionAbandoned,
                ));
            }
            SessionState::Finalized => {
                return Err(OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::SessionFinalized,
                ));
            }
            SessionState::ExposureUncertain(_) | SessionState::Open => {}
        }
        if proposal.attempt_id() != self.attempt_id
            || proposal.staging_name() != self.staging_name
            || proposal.product_name() != self.product_name
        {
            self.abandon_because("abandon-site-3");
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalizeProposalIdentity,
            ));
        }
        let product_length = u64::try_from(self.bytes.len()).map_err(|_| {
            OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalizeLength,
            )
        })?;
        if product_length != proposal.expected_length() {
            self.abandon_because("abandon-site-4");
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalizeLength,
            ));
        }
        let receipt = proposal
            .record_durable_io_success(sha256(&self.bytes), product_length)
            .map_err(|_| {
                self.abandon_because("abandon-site-5");
                OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::DurableReceipt,
                )
            })?;
        self.state = SessionState::Finalized;
        Ok(receipt)
    }

    /// The product bytes assembled by every accepted append.
    pub fn product_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the staging area and returns the assembled product.
    pub fn into_product_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Attempt-scoped staging name reported by the file adapter as a sibling path.
    pub fn staging_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.staging_name)
    }

    /// Product name reported by the file adapter as a sibling path.
    pub fn product_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.product_name)
    }

    pub fn is_abandoned(&self) -> bool {
        matches!(self.state, SessionState::Abandoned)
    }

    pub fn is_exposure_uncertain(&self) -> bool {
        matches!(self.state, SessionState::ExposureUncertain(_))
    }

    /// The first failure this attempt saw, for browser-side diagnosis.
    pub fn first_failure(&self) -> Option<&'static str> {
        self.diagnostic_first_failure
    }

    fn abandon_because(&mut self, tag: &'static str) {
        self.record_first_failure(tag);
        self.state = SessionState::Abandoned;
    }

    fn record_first_failure(&mut self, reason: &'static str) {
        if self.diagnostic_first_failure.is_none() {
            self.diagnostic_first_failure = Some(reason);
        }
    }

    pub fn abandon(&mut self) {
        self.record_first_failure("explicit abandon");
        self.abandon_because("abandon-site-6");
    }
}
