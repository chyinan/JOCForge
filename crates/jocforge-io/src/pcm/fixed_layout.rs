// pattern: Imperative Shell
//! Bounded, interleaved PCM input with an explicit speaker layout.

use jocforge_domain::frontend::channel_scene::{ChannelLayout, ChannelScene, SpeakerRole};
pub use jocforge_domain::frontend::pcm_format::{PcmContainer, PcmSampleFormat};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek};

use super::wave_pcm;

const MAX_READ_FRAMES: usize = 4096;

fn decode(format: PcmSampleFormat, sample: &[u8], padding_mask: u32) -> io::Result<f32> {
    // Align the signed integer to the top of a 32-bit word. Division by
    // 2^31 then normalizes every integer representation with one rounding.
    let word = match format {
        PcmSampleFormat::S16Le => [0, 0, sample[0], sample[1]],
        PcmSampleFormat::S24Le => [0, sample[0], sample[1], sample[2]],
        PcmSampleFormat::S32Le | PcmSampleFormat::F32Le => {
            [sample[0], sample[1], sample[2], sample[3]]
        }
    };
    if format == PcmSampleFormat::F32Le {
        let value = f32::from_le_bytes(word);
        return if (-1.0..=1.0).contains(&value) {
            Ok(value)
        } else {
            Err(invalid("expected a finite float PCM sample in [-1, 1]"))
        };
    }
    if u32::from_le_bytes(word) & padding_mask != 0 {
        return Err(invalid("nonzero padding below WAVE valid bits"));
    }
    Ok(i32::from_le_bytes(word) as f32 / 2_147_483_648.0)
}

/// Hashes the entire seekable input, including WAVE metadata and padding, then
/// rewinds the same handle for decoding.
pub fn pcm_resource_sha256(source: &mut (impl Read + Seek)) -> io::Result<[u8; 32]> {
    pcm_resource_sha256_with_check(source, || Ok(()))
}

/// Allows an offline encode to cancel during either full-resource identity check.
pub fn pcm_resource_sha256_with_check(
    source: &mut (impl Read + Seek),
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<[u8; 32]> {
    source.rewind()?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        check()?;
        match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => digest.update(&buffer[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    source.rewind()?;
    Ok(digest.finalize().into())
}

/// One PCM cursor. Reads preserve the source order recorded in the scene.
#[derive(Debug)]
pub struct PcmReader<R> {
    source: R,
    scene: ChannelScene,
    container: PcmContainer,
    format: PcmSampleFormat,
    valid_bits: u16,
    padding_mask: u32,
    frame_count: Option<u64>,
    remaining_frames: Option<u64>,
    scratch: Vec<u8>,
    failed: bool,
}

impl<R: Read> PcmReader<R> {
    /// Opens headerless PCM in the specified interleaved source order.
    pub fn raw(
        source: R,
        format: PcmSampleFormat,
        sample_rate: u32,
        layout: ChannelLayout,
        order: &[SpeakerRole],
    ) -> io::Result<Self> {
        if sample_rate != 48_000 {
            return Err(invalid("fixed-layout PCM requires 48000 Hz"));
        }
        let scene = ChannelScene::new(layout, order).map_err(|error| invalid(error.to_string()))?;
        Ok(Self::new(
            source,
            scene,
            PcmContainer::Raw,
            format,
            format.bits(),
            None,
        ))
    }

    fn new(
        source: R,
        scene: ChannelScene,
        container: PcmContainer,
        format: PcmSampleFormat,
        valid_bits: u16,
        frame_count: Option<u64>,
    ) -> Self {
        Self {
            source,
            scene,
            container,
            format,
            valid_bits,
            padding_mask: (1u32 << (32 - valid_bits)) - 1,
            frame_count,
            remaining_frames: frame_count,
            scratch: Vec::new(),
            failed: false,
        }
    }

    /// Returns the validated channel roles in physical sample order.
    pub fn scene(&self) -> &ChannelScene {
        &self.scene
    }

    /// Returns the declared WAVE sample-frame count. Raw streams have no header.
    pub fn frame_count(&self) -> Option<u64> {
        self.frame_count
    }

    /// Returns the source container used for provenance.
    pub fn container(&self) -> PcmContainer {
        self.container
    }

    /// Returns the physical sample representation.
    pub fn format(&self) -> PcmSampleFormat {
        self.format
    }

    /// Returns the significant bits in each stored sample.
    pub fn valid_bits(&self) -> u16 {
        self.valid_bits
    }

    /// Reads up to 4096 complete sample frames. An empty block signals EOF.
    ///
    /// A malformed or truncated input makes the cursor terminal. A zero-sized
    /// request is a caller error and leaves the cursor available.
    pub fn read_frames(&mut self, max_frames: usize) -> io::Result<Vec<f32>> {
        if self.failed {
            return Err(invalid("PCM reader stopped after a previous input error"));
        }
        if max_frames == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PCM read size must be positive",
            ));
        }
        let result = self.read_block(max_frames.min(MAX_READ_FRAMES));
        self.failed = result.is_err();
        result
    }

    fn read_block(&mut self, requested: usize) -> io::Result<Vec<f32>> {
        let frames = self
            .remaining_frames
            .map_or(requested, |n| n.min(requested as u64) as usize);
        let width = self.format.bytes_per_sample();
        let block_align = self.scene.order().len() * width;
        self.scratch.resize(frames * block_align, 0);
        let mut filled = 0;
        while filled < self.scratch.len() {
            match self.source.read(&mut self.scratch[filled..]) {
                Ok(0) if self.remaining_frames.is_some() => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "WAVE data ends before its declared length",
                    ));
                }
                Ok(0) => break,
                Ok(read) => filled += read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        if filled % block_align != 0 {
            return Err(invalid("partial interleaved PCM sample frame at EOF"));
        }
        let samples = self.scratch[..filled]
            .chunks_exact(width)
            .map(|bytes| decode(self.format, bytes, self.padding_mask))
            .collect::<io::Result<Vec<_>>>()?;
        if let Some(remaining) = &mut self.remaining_frames {
            *remaining -= (filled / block_align) as u64;
        }
        Ok(samples)
    }
}

impl<R: Read + Seek> PcmReader<R> {
    /// Opens RIFF, RF64 or BW64 WAVE. A valid speaker mask supplies the
    /// physical order. With an absent mask the named layout selects its
    /// documented canonical order, unless the caller supplies another order.
    pub fn wave(
        source: R,
        layout: ChannelLayout,
        order: Option<&[SpeakerRole]>,
    ) -> io::Result<Self> {
        Self::wave_with_layout(source, Some(layout), order)
    }

    /// A complete speaker mask or explicit channel order can identify a unique
    /// layout. A maskless input can also name its layout's canonical order.
    pub fn wave_with_layout(
        mut source: R,
        layout: Option<ChannelLayout>,
        order: Option<&[SpeakerRole]>,
    ) -> io::Result<Self> {
        let header = wave_pcm::read_header(&mut source)?;
        if layout.is_some_and(|layout| usize::from(header.channels) != layout.speakers().len()) {
            return Err(invalid(
                "WAVE channel count differs from the selected layout",
            ));
        }
        let mask = (header.channel_mask != 0)
            .then(|| wave_pcm::mask_roles(header.channel_mask))
            .transpose()?;
        let roles = match (mask.as_deref(), order) {
            (Some(mask), Some(order)) if mask != order => {
                return Err(invalid("WAVE channel mask conflicts with the explicit channel order"));
            }
            (Some(mask), _) => mask,
            (None, Some(order)) => order,
            (None, None) => layout.map(ChannelLayout::speakers).ok_or_else(||
                invalid("WAVE without a speaker mask requires a channel layout or explicit channel order"))?,
        };
        if roles.len() != usize::from(header.channels) {
            return Err(invalid(
                "WAVE channel count differs from the supplied channel order",
            ));
        }
        let scene = if let Some(layout) = layout {
            ChannelScene::new(layout, roles).map_err(|error| invalid(error.to_string()))?
        } else {
            let mut candidates = ChannelLayout::ALL
                .into_iter()
                .filter(|candidate| candidate.speakers().len() == roles.len())
                .filter_map(|candidate| ChannelScene::new(candidate, roles).ok());
            match (candidates.next(), candidates.next()) {
                (Some(scene), None) => scene,
                _ => {
                    return Err(invalid(
                        "WAVE speaker roles do not identify a unique supported layout",
                    ));
                }
            }
        };
        Ok(Self::new(
            source,
            scene,
            PcmContainer::Wave,
            header.format,
            header.valid_bits,
            Some(header.frames),
        ))
    }
}

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
