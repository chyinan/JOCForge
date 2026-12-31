// pattern: Imperative Shell
//! F15P append composition for already prepared source proposals.

#[cfg(target_arch = "wasm32")]
use jocforge_application::flat7x_pair_output::Flat7xElementaryStreamStageProposal;
#[cfg(not(target_arch = "wasm32"))]
use jocforge_application::flat7x_pair_output::Flat7xStreamVerifier;
use jocforge_application::{
    PreparedJobInput,
    flat7x_pair_output::{
        Flat7xAuAppendProposal, Flat7xAuAttemptRetirement, Flat7xAuOutputAfterProposal,
        Flat7xAuOutputOwner, Flat7xPairAppendProposalError,
    },
    output_publication::{
        AdmittedProductionPlan, AttemptId, OutputConfiguration, OutputFinalizedProposal,
        OutputOwnerError, OutputRootBindingError, OutputSourceAfterProposal, OutputSourceProposal,
        OutputStagingOwnerId, ProgrammeId, ProgrammeOutputBinding, ProgrammeOutputFinalizeProposal,
        ProgrammeOutputSourceProposal,
    },
    source_frame_bridge::{
        AnalysisNumericPlanStage, CodecOwnerProposal, CodecOwnerRoot, CodecOwnerStageError,
        Flat7xD0OverlapHistory, MetadataSourceProposal, NoneDrcOwnerAfterProposal,
        SelectedSourceFrameCandidate, SourceFrameBridgeError, prepare_admitted_source_frame,
        stage_codec_owner_after_source_frame, stage_codec_owner_after_source_frame_with_d0_history,
    },
};
#[cfg(not(target_arch = "wasm32"))]
use jocforge_io::atomic_output::AtomicOutputStaging;
#[cfg(target_arch = "wasm32")]
use jocforge_io::atomic_output::MemoryOutputStaging;
use jocforge_io::atomic_output::{Flat7xAtomicAppendFailure, OutputIoError};

/// Attempt-scoped output assembly for this target.
///
/// Natively the product is staged in an attempt file and exposed by an atomic rename. The browser
/// target has no directory to stage into, so the same protocol runs against the isolate's buffer
/// and the terminal hand-off returns those bytes to the caller.
#[cfg(not(target_arch = "wasm32"))]
type OutputStagingCore = AtomicOutputStaging;
#[cfg(target_arch = "wasm32")]
type OutputStagingCore = MemoryOutputStaging;

#[cfg(all(test, feature = "test-support"))]
mod tests;

/// IO staging capability created from one typed programme/output binding.
///
/// The opaque staging-owner identity is kept beside the existing F15 staging
/// configuration; it is not encoded in a filename or F15 state field.
pub struct ProgrammeOutputStaging {
    directory: std::path::PathBuf,
    inner: Option<OutputStagingCore>,
    programme_id: ProgrammeId,
    attempt_id: AttemptId,
    staging_owner_id: OutputStagingOwnerId,
    configuration: OutputConfiguration,
    flat7x_pair_owner: Option<Flat7xAuOutputOwner>,
    #[cfg(not(target_arch = "wasm32"))]
    batch_pairs: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<jocforge_application::flat7x_pair_output::PendingFlat7xBatch>,
}

#[derive(Debug)]
pub enum Flat7xOutputAppendRejection {
    OutputBinding(OutputRootBindingError),
    AttemptMismatch,
    ProgrammeMismatch,
    SourceIdentityMismatch,
    SourceTransactionMismatch,
    FrameExtentMismatch,
    AccessUnitExtentMismatch,
    OutputOffsetMismatch,
    FrameIntegrityMismatch,
}

#[derive(Debug)]
pub enum Flat7xOutputAppendFailure {
    Rejected {
        reason: Flat7xOutputAppendRejection,
        retirement: Flat7xAuAttemptRetirement,
    },
    StagingSetup {
        error: OutputPublicationError,
        retirement: Flat7xAuAttemptRetirement,
    },
    Append(Flat7xAtomicAppendFailure),
    #[cfg(test)]
    MemoryAppend(jocforge_io::flat7x_au_append::Flat7xAuAppendIoFailure),
}

#[derive(Debug)]
pub enum Flat7xPairOutputAppendFailure {
    PairProposal(Flat7xPairAppendProposalError),
    Output(Flat7xOutputAppendFailure),
    OutputOwner(OutputOwnerError),
}

impl Flat7xOutputAppendFailure {
    pub fn retirement(&self) -> &Flat7xAuAttemptRetirement {
        match self {
            Self::Rejected { retirement, .. } | Self::StagingSetup { retirement, .. } => retirement,
            Self::Append(failure) => failure.retirement(),
            #[cfg(test)]
            Self::MemoryAppend(failure) => failure.retirement(),
        }
    }
}

impl ProgrammeOutputStaging {
    /// Captures the typed binding without touching the filesystem.
    pub fn new(directory: &std::path::Path, binding: &ProgrammeOutputBinding) -> Self {
        let configuration = binding.output_configuration().clone();
        Self {
            directory: directory.to_path_buf(),
            inner: None,
            programme_id: binding.programme_id().clone(),
            attempt_id: binding.attempt_id(),
            staging_owner_id: binding.staging_owner_id().clone(),
            configuration,
            flat7x_pair_owner: None,
            #[cfg(not(target_arch = "wasm32"))]
            batch_pairs: false,
            #[cfg(not(target_arch = "wasm32"))]
            pending: None,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn enable_pair_batching(&mut self) {
        self.batch_pairs = true;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn flush_ready_batch(
        &mut self,
        binding: &ProgrammeOutputBinding,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<u64>, String> {
        if !self.pending.as_ref().is_some_and(|batch| batch.ready()) {
            return Ok(None);
        }
        let batch = self.pending.take().expect("ready batch");
        let owner = self
            .ensure_open(binding)
            .map_err(|err| format!("batch staging: {err:?}"))?
            .commit_flat7x_batch(batch, cancelled)
            .map_err(|err| format!("batch commit: {err}"))?;
        let length = owner.durable_length();
        self.flat7x_pair_owner = Some(owner);
        Ok(Some(length))
    }

    pub(crate) fn take_flat7x_pair_output_owner(
        &mut self,
        binding: &ProgrammeOutputBinding,
    ) -> Result<Flat7xAuOutputOwner, OutputPublicationError> {
        self.validate_binding(binding)
            .map_err(OutputPublicationError::Binding)?;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(batch) = self.pending.take() {
            return Ok(batch.into_staging_owner());
        }
        if let Some(owner) = self.flat7x_pair_owner.take() {
            return Ok(owner);
        }
        Flat7xAuOutputOwner::for_target(
            binding.output_configuration().attempt_id(),
            binding.output_configuration().expected_published_aus(),
            binding.output_configuration().flat7x_target().ok_or(
                OutputPublicationError::Flat7xPairOwner("invalid AU extent".into()),
            )?,
        )
        .map_err(|error| OutputPublicationError::Flat7xPairOwner(format!("{error:?}")))
    }

    /// Creates the lazy IO staging adapter from the destination admitted by F15.
    /// No file opens until the first admitted append.
    pub fn from_admitted_plan(
        plan: &jocforge_application::output_publication::AdmittedProductionPlan,
    ) -> Result<Self, OutputPublicationError> {
        // A namespace-free destination is not a directory-shaped identity: the browser target
        // assembles the product in memory, so only the typed binding is used here.
        if plan
            .final_destination()
            .starts_with(jocforge_application::output_publication::MEMORY_DESTINATION_SCHEME)
        {
            return Ok(Self::new(
                std::path::Path::new("memory:/"),
                plan.output_binding(),
            ));
        }
        let final_path = std::path::Path::new(plan.final_destination());
        let parent = final_path
            .parent()
            .filter(|parent| parent.is_absolute())
            .ok_or(OutputPublicationError::Binding(
                OutputRootBindingError::DestinationMismatch,
            ))?;
        let product_name = final_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(OutputPublicationError::Binding(
                OutputRootBindingError::DestinationMismatch,
            ))?;
        let binding = plan.output_binding();
        if product_name != binding.output_configuration().product_name()
            || parent
                .join(binding.output_configuration().staging_name())
                .to_str()
                != Some(plan.staging_namespace())
        {
            return Err(OutputPublicationError::Binding(
                OutputRootBindingError::DestinationMismatch,
            ));
        }
        Ok(Self::new(parent, binding))
    }

    pub fn validate_binding(
        &self,
        binding: &ProgrammeOutputBinding,
    ) -> Result<(), OutputRootBindingError> {
        if &self.programme_id != binding.programme_id() {
            return Err(OutputRootBindingError::ProgrammeIdentityMismatch);
        }
        if self.attempt_id != binding.attempt_id() {
            return Err(OutputRootBindingError::AttemptIdentityMismatch);
        }
        if &self.staging_owner_id != binding.staging_owner_id() {
            return Err(OutputRootBindingError::StagingOwnerMismatch);
        }
        if &self.configuration != binding.output_configuration() {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        Ok(())
    }

    fn ensure_open(
        &mut self,
        binding: &ProgrammeOutputBinding,
    ) -> Result<&mut OutputStagingCore, OutputPublicationError> {
        self.validate_binding(binding)
            .map_err(OutputPublicationError::Binding)?;
        if self.inner.is_none() {
            self.inner = Some(
                #[cfg(not(target_arch = "wasm32"))]
                {
                    AtomicOutputStaging::create(&self.directory, &self.configuration)
                        .map_err(OutputPublicationError::Io)?
                },
                #[cfg(target_arch = "wasm32")]
                {
                    MemoryOutputStaging::create(&self.configuration)
                        .map_err(OutputPublicationError::Io)?
                },
            );
        }
        Ok(self.inner.as_mut().expect("staging was opened"))
    }

    pub fn staging_path(&self) -> std::path::PathBuf {
        self.directory.join(self.configuration.staging_name())
    }

    pub fn candidate_path(&self) -> std::path::PathBuf {
        self.directory.join(self.configuration.product_name())
    }

    pub fn is_abandoned(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(OutputStagingCore::is_abandoned)
    }

    /// Bytes assembled so far on a target without a namespace.
    #[cfg(target_arch = "wasm32")]
    pub fn assembled_len(&self) -> u64 {
        self.inner.as_ref().map_or(0, |core| {
            u64::try_from(core.product_bytes().len()).unwrap_or(u64::MAX)
        })
    }

    /// Consumes the staging area and returns the assembled product.
    ///
    /// Only targets without a file namespace use this: the buffer is the publication target, so
    /// the caller receives exactly the bytes the terminal receipt was minted over.
    #[cfg(target_arch = "wasm32")]
    pub fn into_product_bytes(self) -> Vec<u8> {
        self.inner
            .map(MemoryOutputStaging::into_product_bytes)
            .unwrap_or_default()
    }

    /// Marks the whole attempt unusable after a fatal parent-stage failure.
    pub fn abandon_attempt(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.pending = None;
        }
        if let Some(staging) = self.inner.as_mut() {
            staging.abandon();
        }
    }

    /// Releases this attempt's open staging file and removes its partial PCM output.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn discard_pcm_attempt(&mut self) -> std::io::Result<()> {
        if let Some(mut owned) = self.inner.take() {
            owned.abandon();
            let path = owned.staging_path();
            drop(owned);
            match std::fs::remove_file(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        } else {
            Ok(())
        }
    }

    /// Copies the complete staged stream out of the memory core.
    ///
    /// The browser publishes into an owned buffer, and the Flat7x candidate capture needs the bytes
    /// while still holding the staging handle for retirement afterwards, so this copies instead of
    /// consuming the staging. One programme is a few megabytes, which the copy budget accepts.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn staged_stream_bytes(&self) -> Option<Vec<u8>> {
        self.inner
            .as_ref()
            .map(|core| core.product_bytes().to_vec())
    }

    /// Browser-side diagnosis: the first failure this attempt recorded.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn first_failure(&self) -> Option<&'static str> {
        self.inner.as_ref().and_then(|core| core.first_failure())
    }

    /// Appends one domain-approved Flat7x I0+D0 proposal through the existing atomic adapter.
    ///
    /// The proposal type carries F15's validated paired source receipts. The Flat7x CLI source
    /// stage calls this after the same-source I0/D0 and Integrity proposals have been prepared.
    pub(crate) fn append_flat7x_au<'a>(
        &mut self,
        binding: &ProgrammeOutputBinding,
        proposal: Flat7xAuAppendProposal<'a>,
    ) -> Result<Flat7xAuOutputAfterProposal<'a>, Flat7xOutputAppendFailure> {
        if let Err(reason) = self.validate_flat7x_append(binding, &proposal) {
            return Err(Flat7xOutputAppendFailure::Rejected {
                reason,
                retirement: proposal.retire_staging_failure(),
            });
        }

        let staging = match self.ensure_open(binding) {
            Ok(staging) => staging,
            Err(error) => {
                return Err(Flat7xOutputAppendFailure::StagingSetup {
                    error,
                    retirement: proposal.retire_staging_failure(),
                });
            }
        };

        staging
            .append_flat7x_au(proposal)
            .map_err(Flat7xOutputAppendFailure::Append)
    }

    #[allow(unsafe_code)]
    pub(crate) fn append_flat7x_pair_with_output_proposal<'a>(
        &mut self,
        binding: &ProgrammeOutputBinding,
        pair_proposal: Flat7xAuAppendProposal<'a>,
        output_proposal: ProgrammeOutputSourceProposal,
    ) -> Result<OutputSourceAfterProposal, Flat7xPairOutputAppendFailure> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.batch_pairs {
            if let Err(reason) = self.validate_flat7x_append(binding, &pair_proposal) {
                return Err(Flat7xPairOutputAppendFailure::Output(
                    Flat7xOutputAppendFailure::Rejected {
                        reason,
                        retirement: pair_proposal.retire_staging_failure(),
                    },
                ));
            }
            let OutputSourceProposal::Append(append) = output_proposal.into_proposal() else {
                return Err(Flat7xPairOutputAppendFailure::OutputOwner(
                    OutputOwnerError::AuOrder,
                ));
            };
            let output = append
                .stage_provisional_pair(&pair_proposal)
                .map_err(Flat7xPairOutputAppendFailure::OutputOwner)?;
            self.pending = Some(
                jocforge_application::flat7x_pair_output::PendingFlat7xBatch::start(pair_proposal),
            );
            return Ok(output);
        }
        let pair_after = self
            .append_flat7x_au(binding, pair_proposal)
            .map_err(Flat7xPairOutputAppendFailure::Output)?;

        match output_proposal.into_proposal() {
            OutputSourceProposal::Append(append) => {
                // SAFETY: pair_after came directly from append_flat7x_au, which runs the pair IO
                // writer, syncs the staging file, and verifies exact readback plus each frame CRC.
                let receipt = unsafe { append.record_flat7x_pair_io_success(pair_after.receipt()) }
                    .map_err(Flat7xPairOutputAppendFailure::OutputOwner)?;
                let output_after = append
                    .complete(receipt)
                    .map_err(Flat7xPairOutputAppendFailure::OutputOwner)?;
                self.flat7x_pair_owner = Some(pair_after.into_after_owner());
                Ok(output_after)
            }
            OutputSourceProposal::Suppressed(_) => Err(Flat7xPairOutputAppendFailure::OutputOwner(
                OutputOwnerError::AuOrder,
            )),
        }
    }

    #[cfg(test)]
    fn append_flat7x_au_to_memory_for_test<'a>(
        &self,
        binding: &ProgrammeOutputBinding,
        sink: &mut std::io::Cursor<Vec<u8>>,
        proposal: Flat7xAuAppendProposal<'a>,
    ) -> Result<Flat7xAuOutputAfterProposal<'a>, Flat7xOutputAppendFailure> {
        if let Err(reason) = self.validate_flat7x_append(binding, &proposal) {
            return Err(Flat7xOutputAppendFailure::Rejected {
                reason,
                retirement: proposal.retire_staging_failure(),
            });
        }

        jocforge_io::flat7x_au_append::append_flat7x_au_to_memory(sink, proposal)
            .map_err(Flat7xOutputAppendFailure::MemoryAppend)
    }

    fn validate_flat7x_append(
        &self,
        binding: &ProgrammeOutputBinding,
        proposal: &Flat7xAuAppendProposal<'_>,
    ) -> Result<(), Flat7xOutputAppendRejection> {
        self.validate_binding(binding)
            .map_err(Flat7xOutputAppendRejection::OutputBinding)?;
        if proposal.attempt_id() != self.configuration.attempt_id() {
            return Err(Flat7xOutputAppendRejection::AttemptMismatch);
        }

        let (i0_identity, d0_identity) = proposal.source_identities();
        if i0_identity != d0_identity {
            return Err(Flat7xOutputAppendRejection::SourceIdentityMismatch);
        }
        if i0_identity.programme_id != self.programme_id.as_str() {
            return Err(Flat7xOutputAppendRejection::ProgrammeMismatch);
        }
        if i0_identity.attempt != self.attempt_id.value() {
            return Err(Flat7xOutputAppendRejection::AttemptMismatch);
        }
        if proposal
            .metadata_consumer_transaction_id()
            .is_none_or(|transaction| transaction.as_str() != i0_identity.transaction_id)
        {
            return Err(Flat7xOutputAppendRejection::SourceTransactionMismatch);
        }

        let ledger = proposal.ledger_entry();
        if ledger.metadata_identity()
            != (
                i0_identity.source_index,
                i0_identity.dispatch,
                ledger.au_index(),
            )
            || i0_identity.au_index != Some(ledger.au_index())
        {
            return Err(Flat7xOutputAppendRejection::SourceIdentityMismatch);
        }

        let target = self
            .configuration
            .flat7x_target()
            .ok_or(Flat7xOutputAppendRejection::FrameExtentMismatch)?;
        if ledger.frame_lengths() != (target.i0().frame_bytes(), target.d0().frame_bytes()) {
            return Err(Flat7xOutputAppendRejection::FrameExtentMismatch);
        }
        let expected_access_unit_bytes = target.aggregate_frame_bytes();
        if ledger.length() != expected_access_unit_bytes
            || u32::try_from(proposal.bytes().len()).ok() != Some(expected_access_unit_bytes)
        {
            return Err(Flat7xOutputAppendRejection::AccessUnitExtentMismatch);
        }
        let expected_offset = ledger
            .au_index()
            .value()
            .checked_mul(u64::from(expected_access_unit_bytes))
            .ok_or(Flat7xOutputAppendRejection::OutputOffsetMismatch)?;
        if ledger.offset() != expected_offset {
            return Err(Flat7xOutputAppendRejection::OutputOffsetMismatch);
        }
        if ledger.frame_crc_residuals() != (0, 0) {
            return Err(Flat7xOutputAppendRejection::FrameIntegrityMismatch);
        }

        Ok(())
    }
}

/// Durable attempt-local Flat7x candidate artifact; this carries no production or DONE authority.
#[must_use]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xExperimentalCandidateReceipt {
    attempt_id: String,
    candidate_path: std::path::PathBuf,
    bytes_written: u64,
    sha256: [u8; 32],
    file_sync_completed: bool,
    parent_sync_completed: bool,
}

impl Flat7xExperimentalCandidateReceipt {
    pub fn attempt_id(&self) -> &str {
        &self.attempt_id
    }

    pub fn candidate_path(&self) -> &std::path::Path {
        &self.candidate_path
    }

    pub const fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    pub const fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }

    pub const fn file_sync_completed(&self) -> bool {
        self.file_sync_completed
    }

    pub const fn parent_sync_completed(&self) -> bool {
        self.parent_sync_completed
    }

    pub const fn production_allowed(&self) -> bool {
        false
    }

    pub const fn final_exposure_allowed(&self) -> bool {
        false
    }
}

#[derive(Debug)]
pub enum OutputPublicationError {
    Io(OutputIoError),
    Owner(OutputOwnerError),
    Flat7xPairOwner(String),
    Flat7xPairFinalize(String),
    ExperimentalCandidate(String),
    ExperimentalCandidateRequired,
    Binding(OutputRootBindingError),
}

impl std::fmt::Display for OutputPublicationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Owner(error) => write!(formatter, "{error}"),
            Self::Flat7xPairOwner(error)
            | Self::Flat7xPairFinalize(error)
            | Self::ExperimentalCandidate(error) => write!(formatter, "{error}"),
            Self::ExperimentalCandidateRequired => formatter.write_str(
                "Flat7x must use the experimental candidate capture path; generic final exposure is disabled",
            ),
            Self::Binding(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for OutputPublicationError {}

/// One source's durable F15 result and its matching noncommitting codec-owner proposal.
///
/// The parent still owns installation of both after-values with the other source roots.
#[must_use]
#[derive(Debug)]
pub struct StagedSourceFrameOutput {
    output_after: OutputSourceAfterProposal,
    codec_owner_proposal: CodecOwnerProposal,
}

impl StagedSourceFrameOutput {
    pub const fn output_after(&self) -> &OutputSourceAfterProposal {
        &self.output_after
    }

    pub const fn codec_owner_proposal(&self) -> &CodecOwnerProposal {
        &self.codec_owner_proposal
    }

    pub fn into_parts(self) -> (OutputSourceAfterProposal, CodecOwnerProposal) {
        (self.output_after, self.codec_owner_proposal)
    }
}

/// Errors while joining an accepted F12 source frame to durable F15 output and codec state.
#[derive(Debug)]
pub enum SourceFrameOutputStageError {
    CandidateSourceMismatch,
    CandidateFrameMismatch,
    CandidateAttemptMismatch,
    MissingDurableAppend,
    UnexpectedDurableAppend,
    Output(OutputPublicationError),
    CodecOwner(CodecOwnerStageError),
    SourceFrame(SourceFrameBridgeError),
    OutputPreparation(jocforge_application::output_publication::OutputPublicationPreparationError),
}

impl std::fmt::Display for SourceFrameOutputStageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CandidateSourceMismatch => formatter.write_str("SOURCE_FRAME_OUTPUT_SOURCE"),
            Self::CandidateFrameMismatch => formatter.write_str("SOURCE_FRAME_OUTPUT_BYTES"),
            Self::CandidateAttemptMismatch => formatter.write_str("SOURCE_FRAME_OUTPUT_ATTEMPT"),
            Self::MissingDurableAppend => formatter.write_str("SOURCE_FRAME_OUTPUT_APPEND_MISSING"),
            Self::UnexpectedDurableAppend => {
                formatter.write_str("SOURCE_FRAME_OUTPUT_APPEND_UNEXPECTED")
            }
            Self::Output(error) => write!(formatter, "{error}"),
            Self::CodecOwner(error) => write!(formatter, "{error:?}"),
            Self::SourceFrame(error) => write!(formatter, "{error:?}"),
            Self::OutputPreparation(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for SourceFrameOutputStageError {}

/// Durably stages the already validated F15 proposal for one accepted F12 candidate.
///
/// The caller prepares `output_proposal` with
/// `jocforge_application::output_publication::prepare_output_source_from_candidate`.
/// This function checks candidate source and bytes before touching the staging file, then
/// returns both owner after-values without installing either. The enclosing programme callback
/// remains responsible for replacing the output and codec roots together with its other owners.
pub fn stage_source_frame_output(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    codec_owner: &CodecOwnerRoot,
    candidate: &SelectedSourceFrameCandidate<'_>,
    output_proposal: ProgrammeOutputSourceProposal,
) -> Result<StagedSourceFrameOutput, SourceFrameOutputStageError> {
    stage_source_frame_output_inner(
        staging,
        binding,
        codec_owner,
        candidate,
        output_proposal,
        None,
    )
}

pub fn stage_source_frame_output_with_d0_history(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    codec_owner: &CodecOwnerRoot,
    candidate: &SelectedSourceFrameCandidate<'_>,
    output_proposal: ProgrammeOutputSourceProposal,
    d0_history_after: &Flat7xD0OverlapHistory,
) -> Result<StagedSourceFrameOutput, SourceFrameOutputStageError> {
    stage_source_frame_output_inner(
        staging,
        binding,
        codec_owner,
        candidate,
        output_proposal,
        Some(d0_history_after),
    )
}

fn stage_source_frame_output_inner(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    codec_owner: &CodecOwnerRoot,
    candidate: &SelectedSourceFrameCandidate<'_>,
    output_proposal: ProgrammeOutputSourceProposal,
    d0_history_after: Option<&Flat7xD0OverlapHistory>,
) -> Result<StagedSourceFrameOutput, SourceFrameOutputStageError> {
    let frame = candidate.frame();
    let proposal = output_proposal.proposal();
    if candidate.accepted_codec_frame().attempt_id() != binding.attempt_id()
        || output_proposal.attempt_id() != binding.attempt_id()
    {
        return Err(SourceFrameOutputStageError::CandidateAttemptMismatch);
    }
    let append_expected = match proposal {
        OutputSourceProposal::Suppressed(_) => None,
        OutputSourceProposal::Append(append) => Some(append.frame_bytes()),
    };
    let append_expected = validate_candidate_output_pair(
        &frame.source_index(),
        frame.frame_bytes(),
        &proposal.identity().source_index(),
        append_expected,
    )?;
    if codec_owner.generation().value().checked_add(1).is_none() {
        return Err(SourceFrameOutputStageError::CodecOwner(
            CodecOwnerStageError::GenerationOverflow,
        ));
    }

    let output_after = stage_output_source(staging, binding, output_proposal)
        .map_err(SourceFrameOutputStageError::Output)?;
    let codec_output_after = match (append_expected, output_after.durable_append_receipt()) {
        (true, Some(_)) => Some(&output_after),
        (false, None) => None,
        (true, None) => return Err(SourceFrameOutputStageError::MissingDurableAppend),
        (false, Some(_)) => return Err(SourceFrameOutputStageError::UnexpectedDurableAppend),
    };
    let codec_owner_proposal = match d0_history_after {
        Some(history) => stage_codec_owner_after_source_frame_with_d0_history(
            codec_owner,
            candidate,
            codec_output_after,
            history,
        ),
        None => stage_codec_owner_after_source_frame(codec_owner, candidate, codec_output_after),
    }
    .map_err(SourceFrameOutputStageError::CodecOwner)?;

    Ok(StagedSourceFrameOutput {
        output_after,
        codec_owner_proposal,
    })
}

/// Builds one F12 candidate from same-source owner proposals and durably stages its F15 result.
///
/// The selected BAP value comes from `admitted_plan`. All audio-bearing proposals remain inputs
/// from the approved callback pipeline; the caller retains every owner replacement decision.
#[expect(
    clippy::too_many_arguments,
    reason = "The staging boundary validates each typed owner input before publication"
)]
pub fn stage_admitted_source_frame_output(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    prepared: &PreparedJobInput,
    admitted_plan: &AdmittedProductionPlan,
    codec_owner: &CodecOwnerRoot,
    analysis_stage: &mut AnalysisNumericPlanStage,
    drc_after: &NoneDrcOwnerAfterProposal,
    metadata: &MetadataSourceProposal,
) -> Result<StagedSourceFrameOutput, SourceFrameOutputStageError> {
    if !admitted_plan.is_bound_to(prepared) {
        return Err(SourceFrameOutputStageError::SourceFrame(
            SourceFrameBridgeError::F15AdmissionRejected,
        ));
    }
    let candidate =
        prepare_admitted_source_frame(prepared, admitted_plan, analysis_stage, drc_after, metadata)
            .map_err(SourceFrameOutputStageError::SourceFrame)?;
    let output_proposal =
        jocforge_application::output_publication::prepare_output_source_from_candidate(
            prepared, binding, metadata, &candidate,
        )
        .map_err(SourceFrameOutputStageError::OutputPreparation)?;
    stage_source_frame_output(staging, binding, codec_owner, &candidate, output_proposal)
}

fn validate_candidate_output_pair<SourceIndex: Eq>(
    candidate_source: &SourceIndex,
    candidate_frame: &[u8],
    proposal_source: &SourceIndex,
    proposal_frame: Option<&[u8]>,
) -> Result<bool, SourceFrameOutputStageError> {
    if candidate_source != proposal_source {
        return Err(SourceFrameOutputStageError::CandidateSourceMismatch);
    }
    let Some(proposal_frame) = proposal_frame else {
        return Ok(false);
    };
    if candidate_frame != proposal_frame {
        return Err(SourceFrameOutputStageError::CandidateFrameMismatch);
    }
    Ok(true)
}

/// Applies the approved suppression/append branch. Append returns only after
/// verified readback and durable staging; the owner proposal stays uninstalled.
pub fn stage_output_source(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    proposal: ProgrammeOutputSourceProposal,
) -> Result<OutputSourceAfterProposal, OutputPublicationError> {
    staging
        .validate_binding(binding)
        .map_err(OutputPublicationError::Binding)?;
    binding
        .validate_source_proposal(&proposal)
        .map_err(OutputPublicationError::Binding)?;
    match proposal.into_proposal() {
        OutputSourceProposal::Suppressed(proposal) => Ok(proposal.into_after()),
        OutputSourceProposal::Append(proposal) => {
            let durable_receipt = staging
                .ensure_open(binding)?
                .append(&proposal)
                .map_err(OutputPublicationError::Io)?;
            proposal
                .complete(durable_receipt)
                .map_err(OutputPublicationError::Owner)
        }
    }
}

/// Finalizes only after the parent has prepared a terminal output proposal.
/// The returned after-owner remains a proposal for the enclosing root swap.
pub fn finalize_output(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    proposal: ProgrammeOutputFinalizeProposal,
) -> Result<OutputFinalizedProposal, OutputPublicationError> {
    staging
        .validate_binding(binding)
        .map_err(OutputPublicationError::Binding)?;
    binding
        .validate_finalize_proposal(&proposal)
        .map_err(OutputPublicationError::Binding)?;
    if binding.output_configuration().flat7x_target().is_some() {
        return Err(OutputPublicationError::ExperimentalCandidateRequired);
    }
    let proposal = proposal.into_proposal();
    let receipt = staging
        .ensure_open(binding)?
        .finalize(&proposal)
        .map_err(OutputPublicationError::Io)?;
    proposal
        .complete(receipt)
        .map_err(OutputPublicationError::Owner)
}

/// Writes one complete Flat7x stream to its attempt-local `.candidate.ec3` path.
///
/// The generic output finalize proposal and the complete F15 pair ledger are validated first.
/// The specialized stream stage performs exact extent/ledger/hash checks, file sync and readback;
/// the result is explicitly an experimental candidate and does not install a DONE output root.
pub fn capture_flat7x_experimental_candidate(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    output_proposal: ProgrammeOutputFinalizeProposal,
) -> Result<Flat7xExperimentalCandidateReceipt, OutputPublicationError> {
    staging
        .validate_binding(binding)
        .map_err(OutputPublicationError::Binding)?;
    binding
        .validate_finalize_proposal(&output_proposal)
        .map_err(OutputPublicationError::Binding)?;
    let candidate_path = staging.candidate_path();
    let expected_bytes = binding.output_configuration().expected_product_bytes();
    let attempt_id = binding.output_configuration().attempt_id().to_owned();
    let result = capture_flat7x_candidate_inner(staging, binding, output_proposal);
    match result {
        Ok(receipt) => {
            staging.abandon_attempt();
            Ok(receipt)
        }
        Err(error) => {
            staging.abandon_attempt();
            let observed_bytes = std::fs::metadata(&candidate_path)
                .ok()
                .map(|metadata| metadata.len());
            let failure_receipt = persist_flat7x_candidate_failure(
                &candidate_path,
                &attempt_id,
                expected_bytes,
                observed_bytes,
                &error.to_string(),
            );
            let failure_location = failure_receipt.map_or_else(
                |failure| format!("failure receipt could not be saved: {failure}"),
                |path| format!("failure receipt={}", path.display()),
            );
            Err(OutputPublicationError::ExperimentalCandidate(format!(
                "candidate capture failed: {error}; candidate_bytes={observed_bytes:?}/{expected_bytes}; {failure_location}"
            )))
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "The finalize proposal is accepted once for candidate capture"
)]
fn capture_flat7x_candidate_inner(
    staging: &mut ProgrammeOutputStaging,
    binding: &ProgrammeOutputBinding,
    output_proposal: ProgrammeOutputFinalizeProposal,
) -> Result<Flat7xExperimentalCandidateReceipt, OutputPublicationError> {
    let target = binding.output_configuration().flat7x_target().ok_or(
        OutputPublicationError::ExperimentalCandidate("invalid Flat7x extent".into()),
    )?;
    if binding.output_configuration().frame_bytes() != target.aggregate_frame_bytes() {
        return Err(OutputPublicationError::ExperimentalCandidate(
            "candidate output binding is not the approved Flat7x aggregate".to_owned(),
        ));
    }

    let pair_finalize = staging
        .take_flat7x_pair_output_owner(binding)?
        .prepare_finalize()
        .map_err(|retirement| {
            OutputPublicationError::Flat7xPairFinalize(format!("{retirement:?}"))
        })?;
    let expected_length = output_proposal.proposal().expected_length();
    if pair_finalize.durable_length() != expected_length {
        return Err(OutputPublicationError::ExperimentalCandidate(
            "F15 pair ledger and OutputOwner lengths differ".to_owned(),
        ));
    }
    #[cfg(not(target_arch = "wasm32"))]
    let mut source = std::fs::File::open(staging.staging_path()).map_err(|error| {
        OutputPublicationError::ExperimentalCandidate(format!(
            "could not read complete F15 staging stream: {error}"
        ))
    })?;
    // The browser keeps the staged programme in memory, so the validated extent is read straight
    // out of the buffer instead of a staging file.
    #[cfg(target_arch = "wasm32")]
    let stream_bytes = staging.staged_stream_bytes().ok_or_else(|| {
        OutputPublicationError::ExperimentalCandidate(
            "memory staging has no complete stream".to_owned(),
        )
    })?;
    #[cfg(target_arch = "wasm32")]
    if u64::try_from(stream_bytes.len()).ok() != Some(expected_length) {
        return Err(OutputPublicationError::ExperimentalCandidate(
            "F15 staging stream length differs from the admitted OutputOwner extent".to_owned(),
        ));
    }
    let candidate_path = staging.candidate_path();
    #[cfg(target_arch = "wasm32")]
    let proposal = Flat7xElementaryStreamStageProposal::new(target, &stream_bytes, &pair_finalize)
        .map_err(|error| {
            OutputPublicationError::ExperimentalCandidate(format!(
                "Flat7x stream stage proposal: {error:?}"
            ))
        })?;

    #[cfg(not(target_arch = "wasm32"))]
    {
        let candidate_name = candidate_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                OutputPublicationError::ExperimentalCandidate(
                    "candidate file name is not valid Unicode".to_owned(),
                )
            })?;
        if !candidate_name.ends_with(".candidate.ec3") || candidate_path.exists() {
            return Err(OutputPublicationError::ExperimentalCandidate(
                "Flat7x candidate path must be a new `.candidate.ec3` file".to_owned(),
            ));
        }
        let verifier = Flat7xStreamVerifier::new(target, &pair_finalize).map_err(|error| {
            OutputPublicationError::ExperimentalCandidate(format!(
                "Flat7x stream ledger: {error:?}"
            ))
        })?;
        write_flat7x_candidate_stage_file(candidate_path, &mut source, verifier)
    }

    #[cfg(target_arch = "wasm32")]
    {
        let _ = candidate_path;
        let stage_after =
            jocforge_io::flat7x_elementary_stream_stage::stage_flat7x_elementary_stream_to_memory(
                proposal,
            )
            .map_err(|error| {
                OutputPublicationError::ExperimentalCandidate(format!(
                    "write/readback candidate stream: {error}"
                ))
            })?;
        if stage_after.production_allowed() || stage_after.final_exposure_allowed() {
            return Err(OutputPublicationError::ExperimentalCandidate(
                "Flat7x stream stage unexpectedly enabled production/final exposure".to_owned(),
            ));
        }
        let stage_receipt = stage_after.receipt();
        if !stage_receipt.file_sync_completed() {
            return Err(OutputPublicationError::ExperimentalCandidate(
                "candidate stream receipt is absent".to_owned(),
            ));
        }
        Ok(Flat7xExperimentalCandidateReceipt {
            attempt_id: binding.output_configuration().attempt_id().to_owned(),
            candidate_path: std::path::PathBuf::from("memory://output.candidate.ec3"),
            bytes_written: u64::from(stage_receipt.bytes_written()),
            sha256: *stage_receipt.readback_sha256(),
            file_sync_completed: true,
            parent_sync_completed: true,
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_flat7x_candidate_stage_file(
    candidate_path: std::path::PathBuf,
    source: &mut std::fs::File,
    verifier: Flat7xStreamVerifier<'_>,
) -> Result<Flat7xExperimentalCandidateReceipt, OutputPublicationError> {
    let candidate_name_is_valid = candidate_path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".candidate.ec3"));
    if !candidate_name_is_valid || candidate_path.exists() {
        return Err(OutputPublicationError::ExperimentalCandidate(
            "candidate file name must end with `.candidate.ec3` and be new".to_owned(),
        ));
    }
    let candidate_parent = candidate_path.parent().ok_or_else(|| {
        OutputPublicationError::ExperimentalCandidate("candidate path has no parent".to_owned())
    })?;
    let attempt_id = verifier.attempt_id().to_owned();
    let generation = verifier.owner_generation();
    let mut candidate_file = std::fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&candidate_path)
        .map_err(|error| {
            OutputPublicationError::ExperimentalCandidate(format!("create candidate file: {error}"))
        })?;
    let stage_receipt = match jocforge_io::flat7x_elementary_stream_stage::stage_flat7x_file_to_file(
        source,
        &mut candidate_file,
        verifier,
    ) {
        Ok(after) => after,
        Err(error) => {
            let _ = candidate_file.sync_all();
            return Err(OutputPublicationError::ExperimentalCandidate(format!(
                "write/readback candidate: {error}"
            )));
        }
    };
    if stage_receipt.attempt_id() != attempt_id || stage_receipt.owner_generation() != generation {
        return Err(OutputPublicationError::ExperimentalCandidate(
            "Flat7x file readback receipt belongs to a different finalized ledger".to_owned(),
        ));
    }
    if !stage_receipt.file_sync_completed() {
        return Err(OutputPublicationError::ExperimentalCandidate(
            "candidate file sync receipt is absent".to_owned(),
        ));
    }
    let bytes_written = stage_receipt.bytes_written();
    let sha256 = *stage_receipt.readback_sha256();
    drop(candidate_file);
    jocforge_io::atomic_output::sync_experimental_candidate_directory(candidate_parent).map_err(
        |error| {
            OutputPublicationError::ExperimentalCandidate(format!(
                "candidate directory sync: {error}"
            ))
        },
    )?;
    Ok(Flat7xExperimentalCandidateReceipt {
        attempt_id,
        candidate_path,
        bytes_written,
        sha256,
        file_sync_completed: true,
        parent_sync_completed: true,
    })
}

fn persist_flat7x_candidate_failure(
    candidate_path: &std::path::Path,
    attempt_id: &str,
    expected_bytes: u64,
    observed_bytes: Option<u64>,
    error: &str,
) -> Result<std::path::PathBuf, String> {
    use std::io::Write as _;

    let candidate_name = candidate_path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.ends_with(".candidate.ec3"))
        .ok_or_else(|| "candidate path has no `.candidate.ec3` name".to_owned())?;
    let parent = candidate_path
        .parent()
        .ok_or_else(|| "candidate path has no parent".to_owned())?;
    if !candidate_path.exists() {
        let mut empty_candidate = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(candidate_path)
            .map_err(|error| format!("create failed-candidate extent file: {error}"))?;
        empty_candidate
            .flush()
            .map_err(|error| format!("flush failed-candidate extent file: {error}"))?;
        empty_candidate
            .sync_all()
            .map_err(|error| format!("sync failed-candidate extent file: {error}"))?;
    }
    let observed_bytes = std::fs::metadata(candidate_path)
        .ok()
        .map(|metadata| metadata.len())
        .or(observed_bytes);
    let status = match observed_bytes {
        Some(size) if size == expected_bytes => "FAILED_CANDIDATE_FULL_EXTENT_UNVERIFIED",
        Some(size) if size > 0 => "FAILED_CANDIDATE_PARTIAL_EXTENT",
        _ => "FAILED_CANDIDATE_EMPTY_EXTENT",
    };
    let sidecar_path = candidate_path.with_file_name(format!("{candidate_name}.failure.txt"));
    let candidate_path_text = candidate_path.to_string_lossy().replace(['\r', '\n'], " ");
    let error_text = error.replace(['\r', '\n'], " ");
    let receipt_text = format!(
        "schema=jocforge.flat7x.experimental-candidate-failure.v1\nstatus={status}\nattempt_id={attempt_id}\ncandidate_path={candidate_path_text}\nexpected_bytes={expected_bytes}\nobserved_bytes={observed_bytes:?}\nproduction_allowed=false\nprogramme_done=false\nerror={error_text}\n"
    );
    let mut receipt_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&sidecar_path)
        .map_err(|error| format!("create candidate failure receipt: {error}"))?;
    receipt_file
        .write_all(receipt_text.as_bytes())
        .map_err(|error| format!("write candidate failure receipt: {error}"))?;
    receipt_file
        .flush()
        .map_err(|error| format!("flush candidate failure receipt: {error}"))?;
    receipt_file
        .sync_all()
        .map_err(|error| format!("sync candidate failure receipt: {error}"))?;
    drop(receipt_file);
    jocforge_io::atomic_output::sync_experimental_candidate_directory(parent)
        .map_err(|error| format!("sync candidate failure directory: {error}"))?;
    Ok(sidecar_path)
}
