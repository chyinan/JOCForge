// pattern: Imperative Shell
//! Local-model F15P staging writes for already validated source proposals.

#[cfg(all(test, feature = "test-support"))]
mod tests;

pub mod memory;

pub use memory::MemoryOutputStaging;

#[cfg(windows)]
mod windows_rename;

use crate::flat7x_au_append::{Flat7xAuAppendIoFailure, append_flat7x_au_to_staging_file};
use jocforge_domain::{
    integrity::crc16::eac3_crc16,
    publication::{
        Flat7xAuAppendProposal, Flat7xAuAttemptRetirement, Flat7xAuOutputAfterProposal,
        OutputAppendProposal, OutputConfiguration, OutputDurableAppendReceipt,
        OutputFinalExposureReceipt, OutputFinalizeProposal,
    },
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputIoPhase {
    Setup,
    AppendPreflight,
    AppendWrite,
    AppendReadback,
    AppendFlush,
    AppendFileSync,
    FinalizePreflight,
    FinalizeStagingSync,
    FinalizeIntentWrite,
    FinalizeIntentSync,
    FinalizeRename,
    FinalizeParentSync,
}

impl OutputIoPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup/staging",
            Self::AppendPreflight => "append/preflight",
            Self::AppendWrite => "append/write",
            Self::AppendReadback => "append/readback",
            Self::AppendFlush => "append/flush",
            Self::AppendFileSync => "append/file-sync",
            Self::FinalizePreflight => "finalize/preflight",
            Self::FinalizeStagingSync => "finalize/staging-fsync",
            Self::FinalizeIntentWrite => "finalize/intent-write",
            Self::FinalizeIntentSync => "finalize/intent-fsync",
            Self::FinalizeRename => "finalize/rename",
            Self::FinalizeParentSync => "finalize/parent-sync",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputIoFailure {
    InvalidDirectory,
    InvalidName,
    FinalPathExists,
    StagingPathExists,
    SessionAbandoned,
    SessionFinalized,
    ProposalIdentity,
    StagingLength,
    Io,
    ZeroProgress,
    WriteOverrun,
    ReadbackMismatch,
    CrcMismatch,
    DurableReceipt,
    FinalizeProposalIdentity,
    FinalizeLength,
    IntentPathExists,
    FinalPathExistsAtRename,
    Rename,
    StagingUnlinkAfterPublication,
    ParentFsyncAfterRename,
}

/// Failure while appending one Flat7x pair into this attempt's atomic staging file.
///
/// Every returned error carries the consumed pair proposal's retirement receipt.
#[derive(Debug)]
pub enum Flat7xAtomicAppendFailure {
    AttemptMismatch(Flat7xAuAttemptRetirement),
    SessionAbandoned(Flat7xAuAttemptRetirement),
    SessionFinalized(Flat7xAuAttemptRetirement),
    ExposureUncertain(Flat7xAuAttemptRetirement),
    StagingHandleMissing(Flat7xAuAttemptRetirement),
    Append(Flat7xAuAppendIoFailure),
}

impl Flat7xAtomicAppendFailure {
    pub const fn retirement(&self) -> &Flat7xAuAttemptRetirement {
        match self {
            Self::AttemptMismatch(receipt)
            | Self::SessionAbandoned(receipt)
            | Self::SessionFinalized(receipt)
            | Self::ExposureUncertain(receipt)
            | Self::StagingHandleMissing(receipt) => receipt,
            Self::Append(failure) => failure.retirement(),
        }
    }
}

impl std::fmt::Display for Flat7xAtomicAppendFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AttemptMismatch(_) => {
                formatter.write_str("Flat7x attempt differs from atomic staging attempt")
            }
            Self::SessionAbandoned(_) => {
                formatter.write_str("atomic output staging attempt is abandoned")
            }
            Self::SessionFinalized(_) => {
                formatter.write_str("atomic output staging attempt is finalized")
            }
            Self::ExposureUncertain(_) => {
                formatter.write_str("atomic output staging exposure is uncertain")
            }
            Self::StagingHandleMissing(_) => {
                formatter.write_str("atomic output staging handle is unavailable")
            }
            Self::Append(failure) => write!(formatter, "{failure}"),
        }
    }
}

impl std::error::Error for Flat7xAtomicAppendFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Append(failure) => Some(failure),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct OutputIoError {
    phase: OutputIoPhase,
    failure: OutputIoFailure,
    io_kind: Option<io::ErrorKind>,
}

impl OutputIoError {
    const fn new(phase: OutputIoPhase, failure: OutputIoFailure) -> Self {
        Self {
            phase,
            failure,
            io_kind: None,
        }
    }

    fn from_io(phase: OutputIoPhase, error: &io::Error) -> Self {
        Self {
            phase,
            failure: OutputIoFailure::Io,
            io_kind: Some(error.kind()),
        }
    }

    pub const fn code(&self) -> &'static str {
        "DURABLE_OUTPUT_ERROR"
    }

    pub const fn phase(&self) -> OutputIoPhase {
        self.phase
    }

    pub const fn failure(&self) -> OutputIoFailure {
        self.failure
    }

    pub const fn io_kind(&self) -> Option<io::ErrorKind> {
        self.io_kind
    }
}

impl std::fmt::Display for OutputIoError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}:{}:{:?}",
            self.code(),
            self.phase.as_str(),
            self.failure
        )
    }
}

impl std::error::Error for OutputIoError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionState {
    Open,
    Abandoned,
    ExposureUncertain(OutputIoFailure),
    Finalized,
}

/// Attempt-scoped staging file. It never commits F15P state and never deletes
/// an abandoned file; the parent source transaction owns RETIRED/restart policy.
#[derive(Debug)]
pub struct AtomicOutputStaging {
    directory: PathBuf,
    staging_name: String,
    intent_name: String,
    product_name: String,
    attempt_id: String,
    file: Option<File>,
    write_through: bool,
    state: SessionState,
}

impl AtomicOutputStaging {
    /// Creates the selected attempt staging file with create-new semantics.
    pub fn create(
        directory: &Path,
        configuration: &OutputConfiguration,
    ) -> Result<Self, OutputIoError> {
        let metadata = fs::metadata(directory)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::Setup, &error))?;
        if !metadata.is_dir()
            || !is_single_component(configuration.staging_name())
            || !is_single_component(configuration.intent_name())
            || !is_single_component(configuration.product_name())
        {
            let failure = if metadata.is_dir() {
                OutputIoFailure::InvalidName
            } else {
                OutputIoFailure::InvalidDirectory
            };
            return Err(OutputIoError::new(OutputIoPhase::Setup, failure));
        }

        let product_path = directory.join(configuration.product_name());
        if path_exists(&product_path)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::Setup, &error))?
        {
            return Err(OutputIoError::new(
                OutputIoPhase::Setup,
                OutputIoFailure::FinalPathExists,
            ));
        }

        let staging_path = directory.join(configuration.staging_name());
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        // The paired writer owns its own write/flush/sync receipt protocol.
        let write_through = cfg!(windows) && configuration.flat7x_target().is_none();
        #[cfg(windows)]
        if write_through {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_WRITE_THROUGH;

            options.custom_flags(FILE_FLAG_WRITE_THROUGH);
        }
        let file = options.open(staging_path).map_err(|error| {
            let failure = if error.kind() == io::ErrorKind::AlreadyExists {
                OutputIoFailure::StagingPathExists
            } else {
                OutputIoFailure::Io
            };
            OutputIoError {
                phase: OutputIoPhase::Setup,
                failure,
                io_kind: Some(error.kind()),
            }
        })?;

        Ok(Self {
            directory: directory.to_path_buf(),
            staging_name: configuration.staging_name().to_owned(),
            intent_name: configuration.intent_name().to_owned(),
            product_name: configuration.product_name().to_owned(),
            attempt_id: configuration.attempt_id().to_owned(),
            file: Some(file),
            write_through,
            state: SessionState::Open,
        })
    }

    /// Writes one exact source proposal. Success means complete readback and
    /// durable I/O have finished; parent owner installation remains separate.
    pub fn append(
        &mut self,
        proposal: &OutputAppendProposal,
    ) -> Result<OutputDurableAppendReceipt, OutputIoError> {
        if self.state == SessionState::Abandoned {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendPreflight,
                OutputIoFailure::SessionAbandoned,
            ));
        }
        if self.state == SessionState::Finalized {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendPreflight,
                OutputIoFailure::SessionFinalized,
            ));
        }
        if let SessionState::ExposureUncertain(failure) = self.state {
            return Err(OutputIoError::new(OutputIoPhase::AppendPreflight, failure));
        }

        let result = self.append_inner(proposal);
        if result.is_err() {
            self.state = SessionState::Abandoned;
        }
        result
    }

    /// Sync and verify a complete batch or the final tail before releasing its owner.
    pub fn commit_flat7x_batch(
        &mut self,
        batch: jocforge_domain::publication::PendingFlat7xBatch,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> std::io::Result<jocforge_domain::publication::Flat7xAuOutputOwner> {
        let result = match self.file.as_mut() {
            Some(file)
                if matches!(self.state, SessionState::Open)
                    && batch.attempt_id() == self.attempt_id
                    && batch.ready() =>
            {
                crate::flat7x_batch::commit_flat7x_batch(file, batch, cancelled)
            }
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid batch or staging attempt",
            )),
        };
        if result.is_err() {
            self.abandon();
        }
        result
    }

    /// Appends one complete Flat7x I0+D0 pair through the same attempt-scoped staging handle.
    ///
    /// The pair proposal is consumed on every outcome. Any state, attempt, or IO failure retires
    /// the pair attempt and abandons an open atomic staging session; no final path is exposed.
    pub fn append_flat7x_au<'a>(
        &mut self,
        proposal: Flat7xAuAppendProposal<'a>,
    ) -> Result<Flat7xAuOutputAfterProposal<'a>, Flat7xAtomicAppendFailure> {
        match self.state {
            SessionState::Open => {}
            SessionState::Abandoned => {
                return Err(Flat7xAtomicAppendFailure::SessionAbandoned(
                    proposal.retire_staging_failure(),
                ));
            }
            SessionState::ExposureUncertain(_) => {
                return Err(Flat7xAtomicAppendFailure::ExposureUncertain(
                    proposal.retire_staging_failure(),
                ));
            }
            SessionState::Finalized => {
                return Err(Flat7xAtomicAppendFailure::SessionFinalized(
                    proposal.retire_staging_failure(),
                ));
            }
        }
        if proposal.attempt_id() != self.attempt_id {
            self.state = SessionState::Abandoned;
            return Err(Flat7xAtomicAppendFailure::AttemptMismatch(
                proposal.retire_staging_failure(),
            ));
        }
        let Some(file) = self.file.as_mut() else {
            self.state = SessionState::Abandoned;
            return Err(Flat7xAtomicAppendFailure::StagingHandleMissing(
                proposal.retire_staging_failure(),
            ));
        };

        let result = append_flat7x_au_to_staging_file(file, proposal)
            .map_err(Flat7xAtomicAppendFailure::Append);
        if result.is_err() {
            self.state = SessionState::Abandoned;
        }
        result
    }

    /// Finalizes a terminal F15P proposal. A parent-directory fsync failure
    /// after rename returns no receipt and leaves the visible path untouched.
    pub fn finalize(
        &mut self,
        proposal: &OutputFinalizeProposal,
    ) -> Result<OutputFinalExposureReceipt, OutputIoError> {
        self.finalize_with_parent_sync(proposal, sync_parent_directory)
    }

    fn finalize_with_parent_sync<F>(
        &mut self,
        proposal: &OutputFinalizeProposal,
        parent_sync: F,
    ) -> Result<OutputFinalExposureReceipt, OutputIoError>
    where
        F: FnOnce(&Path) -> io::Result<()>,
    {
        self.finalize_with_parent_sync_and_before_rename(proposal, || Ok(()), parent_sync)
    }

    fn finalize_with_parent_sync_and_before_rename<F, B>(
        &mut self,
        proposal: &OutputFinalizeProposal,
        before_rename: B,
        parent_sync: F,
    ) -> Result<OutputFinalExposureReceipt, OutputIoError>
    where
        F: FnOnce(&Path) -> io::Result<()>,
        B: FnOnce() -> io::Result<()>,
    {
        match self.state {
            SessionState::Abandoned => {
                return Err(OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::SessionAbandoned,
                ));
            }
            SessionState::ExposureUncertain(failure) => {
                return Err(OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    failure,
                ));
            }
            SessionState::Finalized => {
                return Err(OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::SessionFinalized,
                ));
            }
            SessionState::Open => {}
        }

        let result = self.finalize_inner(proposal, before_rename, parent_sync);
        match result {
            Ok(receipt) => {
                self.state = SessionState::Finalized;
                Ok(receipt)
            }
            Err(error) => {
                self.state = if matches!(
                    error.failure(),
                    OutputIoFailure::ParentFsyncAfterRename
                        | OutputIoFailure::StagingUnlinkAfterPublication
                ) {
                    SessionState::ExposureUncertain(error.failure())
                } else {
                    SessionState::Abandoned
                };
                Err(error)
            }
        }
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
        let file = self.file.as_mut().ok_or_else(|| {
            OutputIoError::new(
                OutputIoPhase::AppendPreflight,
                OutputIoFailure::SessionFinalized,
            )
        })?;
        let initial_length = file
            .metadata()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendPreflight, &error))?
            .len();
        if initial_length != proposal.expected_offset() {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendPreflight,
                OutputIoFailure::StagingLength,
            ));
        }

        file.seek(SeekFrom::Start(proposal.expected_offset()))
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendWrite, &error))?;
        let write_calls = match write_all_progress(file, proposal.frame_bytes()) {
            Ok(calls) => calls,
            Err(WriteProgressError::ZeroProgress) => {
                return Err(OutputIoError::new(
                    OutputIoPhase::AppendWrite,
                    OutputIoFailure::ZeroProgress,
                ));
            }
            Err(WriteProgressError::Overrun) => {
                return Err(OutputIoError::new(
                    OutputIoPhase::AppendWrite,
                    OutputIoFailure::WriteOverrun,
                ));
            }
            Err(WriteProgressError::Io(error)) => {
                return Err(OutputIoError::from_io(OutputIoPhase::AppendWrite, &error));
            }
        };

        let frame_bytes = proposal.frame_bytes();
        let frame_length = u64::try_from(frame_bytes.len()).map_err(|_| {
            OutputIoError::new(OutputIoPhase::AppendWrite, OutputIoFailure::WriteOverrun)
        })?;
        let expected_end = proposal
            .expected_offset()
            .checked_add(frame_length)
            .ok_or_else(|| {
                OutputIoError::new(OutputIoPhase::AppendWrite, OutputIoFailure::WriteOverrun)
            })?;
        let resulting_length = file
            .metadata()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendReadback, &error))?
            .len();
        if resulting_length != expected_end {
            return Err(OutputIoError::new(
                OutputIoPhase::AppendReadback,
                OutputIoFailure::StagingLength,
            ));
        }

        file.seek(SeekFrom::Start(proposal.expected_offset()))
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendReadback, &error))?;
        let mut readback = vec![0_u8; frame_bytes.len()];
        file.read_exact(&mut readback)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendReadback, &error))?;
        let readback_sha256 = sha256(&readback);
        if readback.as_slice() != frame_bytes || readback_sha256 != *proposal.frame_sha256() {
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
        file.flush()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendFlush, &error))?;
        // A successful write on a Windows write-through handle already flushes
        // the write without waiting for the file cache's lazy writer. The other
        // staging handles complete durability with an explicit file sync.
        if !self.write_through {
            file.sync_all()
                .map_err(|error| OutputIoError::from_io(OutputIoPhase::AppendFileSync, &error))?;
        }

        // SAFETY: this handle completed write-through or explicit file sync.
        // Its write progress, extent, exact readback, frame hash and CRC were checked.
        unsafe { proposal.record_durable_io_success(write_calls, readback_sha256, crc_residual) }
            .map_err(|_| {
                OutputIoError::new(
                    OutputIoPhase::AppendFileSync,
                    OutputIoFailure::DurableReceipt,
                )
            })
    }

    fn finalize_inner<F, B>(
        &mut self,
        proposal: &OutputFinalizeProposal,
        before_rename: B,
        parent_sync: F,
    ) -> Result<OutputFinalExposureReceipt, OutputIoError>
    where
        F: FnOnce(&Path) -> io::Result<()>,
        B: FnOnce() -> io::Result<()>,
    {
        if proposal.attempt_id() != self.attempt_id
            || proposal.staging_name() != self.staging_name
            || proposal.product_name() != self.product_name
        {
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalizeProposalIdentity,
            ));
        }

        let staging_path = self.directory.join(&self.staging_name);
        let intent_path = self.directory.join(&self.intent_name);
        let product_path = self.directory.join(&self.product_name);
        if path_exists(&product_path)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizePreflight, &error))?
        {
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalPathExists,
            ));
        }

        // Reopen the staging artifact and verify the exact terminal length and
        // complete product digest before any final-path namespace operation.
        drop(self.file.take());
        let mut staging_file = open_staging_for_finalize(&staging_path)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizePreflight, &error))?;
        let staging_length = staging_file
            .metadata()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizePreflight, &error))?
            .len();
        if staging_length != proposal.expected_length() {
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalizeLength,
            ));
        }
        let product_sha256 = hash_file_exact(&mut staging_file, proposal.expected_length())?;
        staging_file
            .flush()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeStagingSync, &error))?;
        staging_file
            .sync_all()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeStagingSync, &error))?;
        drop(staging_file);

        let intent = json!({
            "attempt_id": proposal.attempt_id(),
            "product_length": proposal.expected_length(),
            "product_sha256": hex_lower(&product_sha256),
            "state_sha256": hex_lower(proposal.state_sha256()),
        });
        // serde_json::Value uses sorted map keys, matching the F15P canonical
        // finalize-intent encoding. No BOM or trailing newline is written.
        let intent_bytes = serde_json::to_vec(&intent).map_err(|error| {
            OutputIoError::from_io(OutputIoPhase::FinalizeIntentWrite, &io::Error::other(error))
        })?;
        let mut intent_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&intent_path)
            .map_err(|error| {
                let failure = if error.kind() == io::ErrorKind::AlreadyExists {
                    OutputIoFailure::IntentPathExists
                } else {
                    OutputIoFailure::Io
                };
                OutputIoError {
                    phase: OutputIoPhase::FinalizeIntentWrite,
                    failure,
                    io_kind: Some(error.kind()),
                }
            })?;
        intent_file
            .write_all(&intent_bytes)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeIntentWrite, &error))?;
        intent_file
            .flush()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeIntentSync, &error))?;
        intent_file
            .sync_all()
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeIntentSync, &error))?;
        drop(intent_file);

        // The final namespace operation also checks the destination atomically.
        if path_exists(&product_path)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeRename, &error))?
        {
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizeRename,
                OutputIoFailure::FinalPathExistsAtRename,
            ));
        }
        before_rename().map_err(|error| OutputIoError {
            phase: OutputIoPhase::FinalizeRename,
            failure: OutputIoFailure::Rename,
            io_kind: Some(error.kind()),
        })?;

        #[cfg(windows)]
        let rename_file = windows_rename::open_staging_file_for_rename(&staging_path)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeRename, &error))?;

        #[cfg(windows)]
        let _parent_directory_handle = product_path
            .parent()
            .ok_or(OutputIoError {
                phase: OutputIoPhase::FinalizeRename,
                failure: OutputIoFailure::Rename,
                io_kind: Some(io::ErrorKind::InvalidInput),
            })
            .and_then(|parent| {
                windows_rename::open_parent_directory(parent)
                    .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizeRename, &error))
            })?;

        #[cfg(windows)]
        let rename_result = windows_rename::rename_file_no_replace(&rename_file, &product_path);
        #[cfg(not(windows))]
        let rename_result = fs::hard_link(&staging_path, &product_path);
        rename_result.map_err(|error| final_rename_error(&error))?;

        // The product now names the complete, synced inode. A cleanup failure
        // after this point must report possible product exposure.
        #[cfg(not(windows))]
        fs::remove_file(&staging_path).map_err(|error| OutputIoError {
            phase: OutputIoPhase::FinalizeRename,
            failure: OutputIoFailure::StagingUnlinkAfterPublication,
            io_kind: Some(error.kind()),
        })?;

        #[cfg(windows)]
        drop(rename_file);

        parent_sync(&self.directory).map_err(|error| OutputIoError {
            phase: OutputIoPhase::FinalizeParentSync,
            failure: OutputIoFailure::ParentFsyncAfterRename,
            io_kind: Some(error.kind()),
        })?;

        proposal
            .record_durable_io_success(product_sha256, staging_length)
            .map_err(|_| {
                OutputIoError::new(
                    OutputIoPhase::FinalizeParentSync,
                    OutputIoFailure::DurableReceipt,
                )
            })
    }

    pub fn staging_path(&self) -> PathBuf {
        self.directory.join(&self.staging_name)
    }

    pub fn product_path(&self) -> PathBuf {
        self.directory.join(&self.product_name)
    }

    pub fn is_abandoned(&self) -> bool {
        self.state == SessionState::Abandoned
    }

    /// Retires an open attempt without truncating or exposing its staging artifact.
    pub fn abandon(&mut self) {
        if self.state == SessionState::Open {
            self.state = SessionState::Abandoned;
            drop(self.file.take());
        }
    }

    pub fn is_exposure_uncertain(&self) -> bool {
        matches!(self.state, SessionState::ExposureUncertain(_))
    }
}

#[cfg(windows)]
fn open_staging_for_finalize(path: &Path) -> io::Result<File> {
    windows_rename::open_staging_file(path)
}

#[cfg(not(windows))]
fn open_staging_for_finalize(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).open(path)
}

#[cfg(windows)]
fn final_rename_error(error: &io::Error) -> OutputIoError {
    let failure = if windows_rename::is_destination_exists(error) {
        OutputIoFailure::FinalPathExistsAtRename
    } else {
        OutputIoFailure::Rename
    };
    OutputIoError {
        phase: OutputIoPhase::FinalizeRename,
        failure,
        io_kind: Some(error.kind()),
    }
}

#[cfg(not(windows))]
fn final_rename_error(error: &io::Error) -> OutputIoError {
    OutputIoError {
        phase: OutputIoPhase::FinalizeRename,
        failure: if error.kind() == io::ErrorKind::AlreadyExists {
            OutputIoFailure::FinalPathExistsAtRename
        } else {
            OutputIoFailure::Rename
        },
        io_kind: Some(error.kind()),
    }
}

#[derive(Debug)]
enum WriteProgressError {
    Io(io::Error),
    ZeroProgress,
    Overrun,
}

fn write_all_progress<W: Write>(
    writer: &mut W,
    bytes: &[u8],
) -> Result<Vec<u64>, WriteProgressError> {
    let mut written = 0_usize;
    let mut calls = Vec::new();
    while written < bytes.len() {
        let remaining = bytes.len() - written;
        let count = writer
            .write(&bytes[written..])
            .map_err(WriteProgressError::Io)?;
        calls.push(u64::try_from(count).map_err(|_| WriteProgressError::Overrun)?);
        if count == 0 {
            return Err(WriteProgressError::ZeroProgress);
        }
        if count > remaining {
            return Err(WriteProgressError::Overrun);
        }
        written = written
            .checked_add(count)
            .ok_or(WriteProgressError::Overrun)?;
    }
    Ok(calls)
}

fn is_single_component(value: &str) -> bool {
    let path = Path::new(value);
    let mut components = path.components();
    matches!(components.next(), Some(Component::Normal(name)) if name.to_str() == Some(value))
        && components.next().is_none()
}

fn path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn sync_parent_directory(directory: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        windows_rename::open_parent_directory(directory)?.sync_all()
    }

    #[cfg(not(windows))]
    File::open(directory)?.sync_all()
}

/// Syncs the directory entry for an experimental artifact created with create-new semantics.
pub fn sync_experimental_candidate_directory(directory: &Path) -> io::Result<()> {
    sync_parent_directory(directory)
}

fn hash_file_exact(file: &mut File, expected_length: u64) -> Result<[u8; 32], OutputIoError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizePreflight, &error))?;
    let mut digest = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| OutputIoError::from_io(OutputIoPhase::FinalizePreflight, &error))?;
        if count == 0 {
            break;
        }
        total = total
            .checked_add(u64::try_from(count).map_err(|_| {
                OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::FinalizeLength,
                )
            })?)
            .ok_or_else(|| {
                OutputIoError::new(
                    OutputIoPhase::FinalizePreflight,
                    OutputIoFailure::FinalizeLength,
                )
            })?;
        if total > expected_length {
            return Err(OutputIoError::new(
                OutputIoPhase::FinalizePreflight,
                OutputIoFailure::FinalizeLength,
            ));
        }
        digest.update(&buffer[..count]);
    }
    if total != expected_length {
        return Err(OutputIoError::new(
            OutputIoPhase::FinalizePreflight,
            OutputIoFailure::FinalizeLength,
        ));
    }
    Ok(digest.finalize().into())
}

fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
