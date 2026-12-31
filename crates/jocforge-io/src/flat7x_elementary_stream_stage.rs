// pattern: Imperative Shell
//! Exact-byte writer for caller-owned Flat7x elementary-stream staging files.

use std::{
    error::Error,
    fmt,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

use jocforge_domain::{
    codec::elementary_stream_composer::Flat7xElementaryStreamExtent,
    publication::{
        Flat7xElementaryStreamStageAfterProposal, Flat7xElementaryStreamStageProposal,
        Flat7xElementaryStreamStageReceiptCandidate, Flat7xFileStageReceipt, Flat7xStreamVerifier,
    },
};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xElementaryStreamStageIoPhase {
    Preflight,
    Write,
    Flush,
    FileSync,
    Readback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xElementaryStreamStageIoFailure {
    Io,
    StagingLengthMismatch,
    ProposalExtentMismatch,
    WriteZero,
    WriteCallCountOverflow,
    ReadbackMismatch,
    StageReceiptRejected,
}

#[derive(Debug)]
pub struct Flat7xElementaryStreamStageIoError {
    phase: Flat7xElementaryStreamStageIoPhase,
    failure: Flat7xElementaryStreamStageIoFailure,
    io_kind: Option<io::ErrorKind>,
}

impl Flat7xElementaryStreamStageIoError {
    fn from_io(phase: Flat7xElementaryStreamStageIoPhase, error: &io::Error) -> Self {
        Self {
            phase,
            failure: Flat7xElementaryStreamStageIoFailure::Io,
            io_kind: Some(error.kind()),
        }
    }

    fn new(
        phase: Flat7xElementaryStreamStageIoPhase,
        failure: Flat7xElementaryStreamStageIoFailure,
    ) -> Self {
        Self {
            phase,
            failure,
            io_kind: None,
        }
    }

    pub const fn phase(&self) -> Flat7xElementaryStreamStageIoPhase {
        self.phase
    }

    pub const fn failure(&self) -> Flat7xElementaryStreamStageIoFailure {
        self.failure
    }

    pub const fn io_kind(&self) -> Option<io::ErrorKind> {
        self.io_kind
    }
}

impl fmt::Display for Flat7xElementaryStreamStageIoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Flat7x elementary-stream staging failed at {:?}: {:?}",
            self.phase, self.failure
        )?;
        if let Some(kind) = self.io_kind {
            write!(formatter, " ({kind:?})")?;
        }
        Ok(())
    }
}

impl Error for Flat7xElementaryStreamStageIoError {}

/// Copies verified access units in bounded batches, then verifies the durable file in full.
pub fn stage_flat7x_file_to_file<'a>(
    source: &mut File,
    file: &mut File,
    mut verifier: Flat7xStreamVerifier<'a>,
) -> Result<Flat7xFileStageReceipt<'a>, Flat7xElementaryStreamStageIoError> {
    use Flat7xElementaryStreamStageIoPhase::{
        FileSync, Flush, Preflight, Readback, Write as WritePhase,
    };
    let io_error =
        |phase| move |error: io::Error| Flat7xElementaryStreamStageIoError::from_io(phase, &error);
    let failed = Flat7xElementaryStreamStageIoError::new;
    let length = verifier.byte_length();
    if source.metadata().map_err(io_error(Preflight))?.len() != length {
        return Err(failed(
            Preflight,
            Flat7xElementaryStreamStageIoFailure::ProposalExtentMismatch,
        ));
    }
    if file.seek(SeekFrom::End(0)).map_err(io_error(Preflight))? != 0 {
        return Err(failed(
            Preflight,
            Flat7xElementaryStreamStageIoFailure::StagingLengthMismatch,
        ));
    }
    source.rewind().map_err(io_error(Preflight))?;
    const BATCH_BYTES: usize = 256 * 1024;
    let au_bytes = verifier.au_bytes();
    let mut batch = vec![0; (BATCH_BYTES / au_bytes).max(1) * au_bytes];
    let mut written = 0;
    while written < length {
        let count = usize::try_from((length - written).min(batch.len() as u64)).map_err(|_| {
            failed(
                Preflight,
                Flat7xElementaryStreamStageIoFailure::ProposalExtentMismatch,
            )
        })?;
        let bytes = &mut batch[..count];
        source.read_exact(bytes).map_err(io_error(Preflight))?;
        for au in bytes.chunks(au_bytes) {
            verifier.accept_access_unit(au).map_err(|_| {
                failed(
                    Preflight,
                    Flat7xElementaryStreamStageIoFailure::StageReceiptRejected,
                )
            })?;
        }
        file.write_all(bytes).map_err(io_error(WritePhase))?;
        written += count as u64;
    }
    file.flush().map_err(io_error(Flush))?;
    file.sync_all().map_err(io_error(FileSync))?;
    if file.seek(SeekFrom::End(0)).map_err(io_error(Readback))? != length
        || source.seek(SeekFrom::End(0)).map_err(io_error(Readback))? != length
    {
        return Err(failed(
            Readback,
            Flat7xElementaryStreamStageIoFailure::StagingLengthMismatch,
        ));
    }
    source.rewind().map_err(io_error(Readback))?;
    file.rewind().map_err(io_error(Readback))?;
    let mut source_buffer = batch;
    let mut read_buffer = vec![0; source_buffer.len()];
    let mut remaining = length;
    let mut digest = Sha256::new();
    while remaining > 0 {
        let count = remaining.min(read_buffer.len() as u64) as usize;
        source
            .read_exact(&mut source_buffer[..count])
            .map_err(io_error(Readback))?;
        file.read_exact(&mut read_buffer[..count])
            .map_err(io_error(Readback))?;
        if source_buffer[..count] != read_buffer[..count] {
            return Err(failed(
                Readback,
                Flat7xElementaryStreamStageIoFailure::ReadbackMismatch,
            ));
        }
        digest.update(&read_buffer[..count]);
        remaining -= count as u64;
    }
    verifier
        .finish_file_stage(written, digest.finalize().into(), true, true)
        .map_err(|_| {
            failed(
                Readback,
                Flat7xElementaryStreamStageIoFailure::StageReceiptRejected,
            )
        })
}

#[derive(Debug)]
struct StagingWriteEvidence {
    bytes_written: u32,
    write_call_count: u32,
    readback_sha256: [u8; 32],
}

/// Writes, flushes, syncs, and reads back one complete proposal on a caller-created unique temp file.
///
/// The caller must create the temporary destination with create-new semantics and abandon it after
/// every error. This adapter accepts no final path and performs no rename or exposure.
pub fn stage_flat7x_elementary_stream_to_file<'finalize>(
    file: &mut File,
    proposal: Flat7xElementaryStreamStageProposal<'_, 'finalize>,
) -> Result<Flat7xElementaryStreamStageAfterProposal<'finalize>, Flat7xElementaryStreamStageIoError>
{
    let extent = proposal.extent();
    let evidence = write_and_readback_staging(file, proposal.stream_bytes(), extent, |file| {
        file.sync_all()
    })?;

    let receipt = Flat7xElementaryStreamStageReceiptCandidate::new(
        &proposal,
        evidence.bytes_written,
        evidence.write_call_count,
        evidence.readback_sha256,
        true,
        true,
    );
    proposal.complete(receipt).map_err(|_| {
        Flat7xElementaryStreamStageIoError::new(
            Flat7xElementaryStreamStageIoPhase::Readback,
            Flat7xElementaryStreamStageIoFailure::StageReceiptRejected,
        )
    })
}

/// Writes and reads back one complete proposal into an owned buffer.
///
/// Same protocol as the file adapter without a filesystem: the buffer is created here, so the
/// caller still receives only a receipt and never a destination path.
pub fn stage_flat7x_elementary_stream_to_memory<'finalize>(
    proposal: Flat7xElementaryStreamStageProposal<'_, 'finalize>,
) -> Result<Flat7xElementaryStreamStageAfterProposal<'finalize>, Flat7xElementaryStreamStageIoError>
{
    let extent = proposal.extent();
    let mut sink = std::io::Cursor::new(Vec::new());
    let evidence =
        write_and_readback_staging(&mut sink, proposal.stream_bytes(), extent, |sink| {
            sink.flush()
        })?;

    let receipt = Flat7xElementaryStreamStageReceiptCandidate::new(
        &proposal,
        evidence.bytes_written,
        evidence.write_call_count,
        evidence.readback_sha256,
        true,
        true,
    );
    proposal.complete(receipt).map_err(|_| {
        Flat7xElementaryStreamStageIoError::new(
            Flat7xElementaryStreamStageIoPhase::Readback,
            Flat7xElementaryStreamStageIoFailure::StageReceiptRejected,
        )
    })
}

fn write_and_readback_staging<S, Sync>(
    file: &mut S,
    bytes: &[u8],
    extent: Flat7xElementaryStreamExtent,
    sync_all: Sync,
) -> Result<StagingWriteEvidence, Flat7xElementaryStreamStageIoError>
where
    S: Read + Write + Seek,
    Sync: FnOnce(&mut S) -> io::Result<()>,
{
    let expected_bytes = extent.byte_length();
    let actual_start = file.seek(SeekFrom::End(0)).map_err(|error| {
        Flat7xElementaryStreamStageIoError::from_io(
            Flat7xElementaryStreamStageIoPhase::Preflight,
            &error,
        )
    })?;
    if actual_start != 0 {
        return Err(Flat7xElementaryStreamStageIoError::new(
            Flat7xElementaryStreamStageIoPhase::Preflight,
            Flat7xElementaryStreamStageIoFailure::StagingLengthMismatch,
        ));
    }
    let expected_bits = expected_bytes.checked_mul(8).ok_or_else(|| {
        Flat7xElementaryStreamStageIoError::new(
            Flat7xElementaryStreamStageIoPhase::Preflight,
            Flat7xElementaryStreamStageIoFailure::ProposalExtentMismatch,
        )
    })?;
    if u32::try_from(bytes.len()).ok() != Some(expected_bytes)
        || extent.bit_length() != expected_bits
    {
        return Err(Flat7xElementaryStreamStageIoError::new(
            Flat7xElementaryStreamStageIoPhase::Preflight,
            Flat7xElementaryStreamStageIoFailure::ProposalExtentMismatch,
        ));
    }
    let expected_end = actual_start
        .checked_add(u64::from(expected_bytes))
        .ok_or_else(|| {
            Flat7xElementaryStreamStageIoError::new(
                Flat7xElementaryStreamStageIoPhase::Preflight,
                Flat7xElementaryStreamStageIoFailure::ProposalExtentMismatch,
            )
        })?;

    let mut remaining = bytes;
    let mut write_call_count = 0_u32;
    while !remaining.is_empty() {
        let written = file.write(remaining).map_err(|error| {
            Flat7xElementaryStreamStageIoError::from_io(
                Flat7xElementaryStreamStageIoPhase::Write,
                &error,
            )
        })?;
        if written == 0 {
            return Err(Flat7xElementaryStreamStageIoError::new(
                Flat7xElementaryStreamStageIoPhase::Write,
                Flat7xElementaryStreamStageIoFailure::WriteZero,
            ));
        }
        write_call_count = write_call_count.checked_add(1).ok_or_else(|| {
            Flat7xElementaryStreamStageIoError::new(
                Flat7xElementaryStreamStageIoPhase::Write,
                Flat7xElementaryStreamStageIoFailure::WriteCallCountOverflow,
            )
        })?;
        remaining = &remaining[written..];
    }

    file.flush().map_err(|error| {
        Flat7xElementaryStreamStageIoError::from_io(
            Flat7xElementaryStreamStageIoPhase::Flush,
            &error,
        )
    })?;
    sync_all(file).map_err(|error| {
        Flat7xElementaryStreamStageIoError::from_io(
            Flat7xElementaryStreamStageIoPhase::FileSync,
            &error,
        )
    })?;

    let actual_end = file.seek(SeekFrom::End(0)).map_err(|error| {
        Flat7xElementaryStreamStageIoError::from_io(
            Flat7xElementaryStreamStageIoPhase::Readback,
            &error,
        )
    })?;
    if actual_end != expected_end {
        return Err(Flat7xElementaryStreamStageIoError::new(
            Flat7xElementaryStreamStageIoPhase::Readback,
            Flat7xElementaryStreamStageIoFailure::StagingLengthMismatch,
        ));
    }
    file.seek(SeekFrom::Start(0)).map_err(|error| {
        Flat7xElementaryStreamStageIoError::from_io(
            Flat7xElementaryStreamStageIoPhase::Readback,
            &error,
        )
    })?;

    let mut readback_hash = Sha256::new();
    let mut offset = 0;
    let mut read_buffer = [0_u8; 8_192];
    while offset < bytes.len() {
        let chunk_length = (bytes.len() - offset).min(read_buffer.len());
        file.read_exact(&mut read_buffer[..chunk_length])
            .map_err(|error| {
                Flat7xElementaryStreamStageIoError::from_io(
                    Flat7xElementaryStreamStageIoPhase::Readback,
                    &error,
                )
            })?;
        if read_buffer[..chunk_length] != bytes[offset..offset + chunk_length] {
            return Err(Flat7xElementaryStreamStageIoError::new(
                Flat7xElementaryStreamStageIoPhase::Readback,
                Flat7xElementaryStreamStageIoFailure::ReadbackMismatch,
            ));
        }
        readback_hash.update(&read_buffer[..chunk_length]);
        offset += chunk_length;
    }

    Ok(StagingWriteEvidence {
        bytes_written: expected_bytes,
        write_call_count,
        readback_sha256: readback_hash.finalize().into(),
    })
}

#[cfg(test)]
mod tests;
