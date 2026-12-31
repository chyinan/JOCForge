// pattern: Functional Core
//! An unpublished batch of validated pairs. Its tentative owner stays private until readback.

use super::{
    Flat7xAuAppendProposal, Flat7xAuAttemptRetirement, Flat7xAuOutputOwner,
    Flat7xAuSourceReceiptInput,
};
use crate::profile::Flat7xAuByteSequenceCandidate;
use sha2::{Digest, Sha256};

pub const MAX_PENDING_PAIRS: usize = 256;

#[derive(Debug)]
pub enum Flat7xBatchError {
    Full,
    Rejected(Flat7xAuAttemptRetirement),
    InvalidReadback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PendingBytes {
    pub(super) start: u64,
    pub(super) units: usize,
    bytes: Vec<u8>,
}

/// Only validated proposals can enter the batch. A failed transition consumes the attempt.
#[must_use]
pub struct PendingFlat7xBatch {
    start: u64,
    units: usize,
    bytes: Vec<u8>,
    tentative: Flat7xAuOutputOwner,
}

impl PendingFlat7xBatch {
    pub fn start(mut first: Flat7xAuAppendProposal<'_>) -> Self {
        let mut batch = first
            .after_owner
            .pending
            .take()
            .unwrap_or_else(|| PendingBytes {
                start: first.ledger_entry.offset(),
                units: 0,
                bytes: Vec::with_capacity(first.bytes().len() * MAX_PENDING_PAIRS),
            });
        batch.bytes.extend_from_slice(first.bytes());
        Self {
            start: batch.start,
            units: batch.units + 1,
            bytes: batch.bytes,
            tentative: first.after_owner,
        }
    }

    /// Carry the unverified prefix into the next proposal. Ordinary append and
    /// finalization cannot release an owner with an outstanding prefix.
    pub fn into_staging_owner(mut self) -> Flat7xAuOutputOwner {
        self.tentative.pending = Some(PendingBytes {
            start: self.start,
            units: self.units,
            bytes: self.bytes,
        });
        self.tentative
    }

    pub fn attempt_id(&self) -> &str {
        self.tentative.attempt_id()
    }

    pub fn ready(&self) -> bool {
        self.units == MAX_PENDING_PAIRS || self.tentative.is_complete()
    }

    pub fn stage(
        mut self,
        sequence: Flat7xAuByteSequenceCandidate,
        receipts: Flat7xAuSourceReceiptInput<'_>,
    ) -> Result<Self, Flat7xBatchError> {
        if self.units == MAX_PENDING_PAIRS {
            return Err(Flat7xBatchError::Full);
        }
        let next = self
            .tentative
            .stage_next_access_unit(sequence, receipts)
            .map_err(Flat7xBatchError::Rejected)?;
        self.bytes.extend_from_slice(next.bytes());
        self.tentative = next.after_owner;
        self.units += 1;
        Ok(self)
    }

    pub const fn units(&self) -> usize {
        self.units
    }

    pub const fn offset(&self) -> u64 {
        self.start
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Releases the new owner only once the full readback matches every ledger entry.
    ///
    /// # Safety
    /// The trusted file adapter must have synced the complete batch at this exact offset
    /// and read it back from the same attempt file. This verifies the data, not the IO effects.
    #[allow(unsafe_code)]
    pub unsafe fn accept_durable_readback(
        self,
        readback: &[u8],
    ) -> Result<Flat7xAuOutputOwner, Flat7xBatchError> {
        let ledger = self.tentative.ledger();
        let entries = &ledger[ledger.len() - self.units..];
        let width = self.bytes.len() / self.units;
        if readback != self.bytes
            || entries
                .iter()
                .zip(readback.chunks_exact(width))
                .any(|(entry, pair)| {
                    let digest: [u8; 32] = Sha256::digest(pair).into();
                    &digest != entry.au_sha256()
                })
        {
            return Err(Flat7xBatchError::InvalidReadback);
        }
        Ok(self.tentative)
    }
}
