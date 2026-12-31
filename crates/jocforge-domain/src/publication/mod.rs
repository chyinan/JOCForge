// pattern: Functional Core
//! Selected-profile keyless output proposals and durable ledger semantics.

mod flat7x_au_output;
mod flat7x_elementary_stream_stage;

mod output_owner;
#[cfg(feature = "test-support")]
pub mod test_support;

#[cfg(test)]
mod tests;

pub use flat7x_au_output::{
    Flat7xAuAppendProposal, Flat7xAuAppendReceiptCandidate, Flat7xAuAttemptRetirement,
    Flat7xAuAttemptRetirementReason, Flat7xAuFinalizeProposal, Flat7xAuIntegrityFrameReceipt,
    Flat7xAuOutputAfterProposal, Flat7xAuOutputLedgerEntry, Flat7xAuOutputOwner,
    Flat7xAuOutputOwnerError, Flat7xAuSourceReceiptInput, Flat7xBatchError, MAX_PENDING_PAIRS,
    PendingFlat7xBatch, StreamPairFrames,
};
pub use flat7x_elementary_stream_stage::{
    Flat7xElementaryStreamStageAfterProposal, Flat7xElementaryStreamStageProposal,
    Flat7xElementaryStreamStageProposalError, Flat7xElementaryStreamStageReceiptCandidate,
    Flat7xFileStageReceipt, Flat7xStreamVerifier,
};
pub use output_owner::{
    OutputAppendProposal, OutputConfiguration, OutputDurableAppendReceipt,
    OutputFinalExposureReceipt, OutputFinalizeProposal, OutputFinalizedProposal, OutputOwner,
    OutputOwnerCommitReceipt, OutputOwnerError, OutputOwnerStateReference, OutputProvider,
    OutputSourceAfterProposal, OutputSourceCommitReceipt, OutputSourceIdentity,
    OutputSourceProposal, OutputSuppressedSourceProposal,
};
