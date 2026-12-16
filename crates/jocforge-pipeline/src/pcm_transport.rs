// pattern: Imperative Shell
//! Moves bounded PCM reads and complete access units between host streams.

use crate::pcm_stream::{PcmEncoderSession, PcmStreamConfig, PullResult};
pub use jocforge_io::pcm::fixed_layout::PcmReader;
use std::{
    io::{self, Read, Write},
    path::Path,
};

/// Selects the default session gate or the explicitly requested experimental Flat7x path.
#[derive(Clone, Copy, Debug)]
pub enum StreamAdmission {
    Standard,
    ExperimentalFlat7x,
}

/// Pushes the input in bounded blocks and flushes each complete AU to the host.
pub fn write_pcm_stream(
    mut reader: PcmReader<impl Read>,
    writer: &mut impl Write,
    config: PcmStreamConfig,
    admission: StreamAdmission,
) -> io::Result<()> {
    let scene = reader.scene();
    if config.channel_layout != scene.layout()
        || config
            .channel_order
            .as_deref()
            .unwrap_or(config.channel_layout.speakers())
            != scene.order()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "stream input speaker order differs from the codec configuration",
        ));
    }
    let channels = scene.order().len();
    let mut session = match admission {
        StreamAdmission::Standard => PcmEncoderSession::new(config),
        StreamAdmission::ExperimentalFlat7x => PcmEncoderSession::new_experimental_flat7x(config),
    }
    .map_err(io::Error::other)?;
    loop {
        let block = reader.read_frames(1536)?;
        if block.is_empty() {
            break;
        }
        let mut samples = block.as_slice();
        while !samples.is_empty() {
            let consumed = session
                .push_interleaved(samples)
                .map_err(io::Error::other)?;
            samples = &samples[consumed * channels..];
            while let PullResult::AccessUnit(au) = session.pull().map_err(io::Error::other)? {
                writer.write_all(&au.bytes)?;
                writer.flush()?;
            }
        }
    }
    session.finish().map_err(io::Error::other)?;
    loop {
        match session.pull().map_err(io::Error::other)? {
            PullResult::AccessUnit(au) => {
                writer.write_all(&au.bytes)?;
                writer.flush()?;
            }
            PullResult::Finished => return Ok(()),
            PullResult::NeedInput => {
                return Err(io::Error::other("encoder requested PCM after end of input"));
            }
        }
    }
}

/// Publishes a streamed encode to a new file after draining its last complete AU.
pub fn write_pcm_stream_file(
    reader: PcmReader<impl Read>,
    path: &Path,
    config: PcmStreamConfig,
    admission: StreamAdmission,
) -> io::Result<()> {
    if matches!(admission, StreamAdmission::ExperimentalFlat7x) {
        crate::encode_request::validate_flat7x_experimental_candidate_path(path)
            .map_err(io::Error::other)?;
    }
    if path.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "output already exists",
        ));
    }
    let mut staging = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    write_pcm_stream(reader, staging.as_file_mut(), config, admission)?;
    if staging.as_file().metadata()?.len() == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PCM input produced no access units",
        ));
    }
    staging.as_file().sync_all()?;
    staging.persist_noclobber(path)?;
    Ok(())
}
