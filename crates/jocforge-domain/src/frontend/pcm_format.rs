// pattern: Functional Core
//! Storage formats accepted by the fixed-channel PCM input adapters.

use std::{fmt, str::FromStr};

/// The byte sequence covered by an offline input resource digest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmContainer {
    Raw,
    Wave,
}

/// One little-endian packed sample in a raw stream or a WAVE data chunk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmSampleFormat {
    S16Le,
    S24Le,
    S32Le,
    F32Le,
}

impl PcmSampleFormat {
    pub const fn bits(self) -> u16 {
        match self {
            Self::S16Le => 16,
            Self::S24Le => 24,
            Self::S32Le | Self::F32Le => 32,
        }
    }

    pub const fn bytes_per_sample(self) -> usize {
        (self.bits() / 8) as usize
    }
}

impl fmt::Display for PcmSampleFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::S16Le => "s16le",
            Self::S24Le => "s24le",
            Self::S32Le => "s32le",
            Self::F32Le => "f32le",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsePcmSampleFormatError;

impl fmt::Display for ParsePcmSampleFormatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("expected s16le, s24le, s32le, or f32le")
    }
}

impl std::error::Error for ParsePcmSampleFormatError {}

impl FromStr for PcmSampleFormat {
    type Err = ParsePcmSampleFormatError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "s16le" => Ok(Self::S16Le),
            "s24le" => Ok(Self::S24Le),
            "s32le" => Ok(Self::S32Le),
            "f32le" => Ok(Self::F32Le),
            _ => Err(ParsePcmSampleFormatError),
        }
    }
}
