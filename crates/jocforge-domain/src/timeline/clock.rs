// pattern: Functional Core
use super::{
    AdmSampleCount, CodecSourceIndex, FrontendCallbackIndex, JocDispatchIndex,
    JocGeneratedWriterIndex, JocPoppedWriterIndex, NormalCallbackCount, OrdinaryPayloadWriterIndex,
    PublishedAuIndex,
};

const SAMPLES_PER_CALLBACK: u64 = 1536;
const CACHED_DRAINS: u64 = 4;
const PRIMING_CALLBACKS: u64 = 2;
const PRIMING_CALLBACKS_U32: u32 = 2;
const SUPPRESSED_SOURCES: u64 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClockError {
    ZeroSampleCount,
    ArithmeticOverflow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProgrammeCounts {
    normal: NormalCallbackCount,
    padding: u64,
    total: u64,
    sources: u64,
    published: u64,
    last_real: u64,
}
impl ProgrammeCounts {
    pub const fn as_tuple(self) -> (u64, u64, u64, u64, u64, u64) {
        (
            self.normal.value(),
            self.padding,
            self.total,
            self.sources,
            self.published,
            self.last_real,
        )
    }
    pub fn ordinary_pending(self) -> [OrdinaryPayloadWriterIndex; 2] {
        [
            OrdinaryPayloadWriterIndex::new(self.published),
            OrdinaryPayloadWriterIndex::new(self.published + 1),
        ]
    }
    pub fn joc_pending(self) -> JocGeneratedWriterIndex {
        JocGeneratedWriterIndex::new(self.sources - 1)
    }
}

pub fn programme_counts(samples: AdmSampleCount) -> Result<ProgrammeCounts, ClockError> {
    let n = samples.value();
    let rounded = n
        .checked_add(SAMPLES_PER_CALLBACK - 1)
        .ok_or(ClockError::ArithmeticOverflow)?;
    let normal = rounded / SAMPLES_PER_CALLBACK;
    let total = normal
        .checked_add(CACHED_DRAINS)
        .ok_or(ClockError::ArithmeticOverflow)?;
    let sources = total
        .checked_sub(PRIMING_CALLBACKS)
        .ok_or(ClockError::ArithmeticOverflow)?;
    let published = sources
        .checked_sub(SUPPRESSED_SOURCES)
        .ok_or(ClockError::ArithmeticOverflow)?;
    let rem = n % SAMPLES_PER_CALLBACK;
    let last_real = if rem == 0 { SAMPLES_PER_CALLBACK } else { rem };
    let padding = SAMPLES_PER_CALLBACK - last_real;
    Ok(ProgrammeCounts {
        normal: NormalCallbackCount::new(normal),
        padding,
        total,
        sources,
        published,
        last_real,
    })
}
/// One overlap block of delay in the fixed PCM codec path, measured at core decoder output.
pub const PCM_CODEC_DELAY_SAMPLES: u32 = 256;

/// Maps decoded fixed-PCM access units to the original programme sample timeline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PcmPresentationTiming {
    samples: u64,
    published_aus: u64,
}

impl PcmPresentationTiming {
    pub fn new(samples: u64) -> Result<Self, ClockError> {
        if samples == 0 {
            return Err(ClockError::ZeroSampleCount);
        }
        let coded_samples = samples
            .checked_add(u64::from(PCM_CODEC_DELAY_SAMPLES))
            .ok_or(ClockError::ArithmeticOverflow)?;
        Ok(Self {
            samples,
            published_aus: coded_samples.div_ceil(SAMPLES_PER_CALLBACK),
        })
    }

    pub const fn published_aus(self) -> u64 {
        self.published_aus
    }

    /// First valid programme sample in the AU, clamped to the programme end.
    pub fn au_source_start(self, index: u64) -> u64 {
        index
            .saturating_mul(SAMPLES_PER_CALLBACK)
            .saturating_sub(u64::from(PCM_CODEC_DELAY_SAMPLES))
            .min(self.samples)
    }

    /// Decoded prefix to skip before the AU's programme samples.
    pub fn au_skip_samples(self, index: u64) -> u32 {
        if index == 0 {
            PCM_CODEC_DELAY_SAMPLES
        } else {
            0
        }
    }

    pub fn au_valid_samples(self, index: u64) -> u32 {
        (self.au_source_start(index.saturating_add(1)) - self.au_source_start(index)) as u32
    }
}

/// Real reader counts and codec coverage for fixed PCM. The two clocks share a sample rate.
pub fn pcm_programme_counts(samples: AdmSampleCount) -> Result<ProgrammeCounts, ClockError> {
    let mut counts = programme_counts(samples)?;
    let published = PcmPresentationTiming::new(samples.value())?.published_aus();
    let sources = published
        .checked_add(SUPPRESSED_SOURCES)
        .ok_or(ClockError::ArithmeticOverflow)?;
    counts.total = sources
        .checked_add(PRIMING_CALLBACKS)
        .ok_or(ClockError::ArithmeticOverflow)?;
    counts.sources = sources;
    counts.published = published;
    Ok(counts)
}

pub fn source_for_callback(g: FrontendCallbackIndex) -> Option<CodecSourceIndex> {
    g.value()
        .checked_sub(PRIMING_CALLBACKS_U32)
        .map(|source| CodecSourceIndex::new(u64::from(source)))
}
impl CodecSourceIndex {
    pub fn dispatch(self) -> Result<JocDispatchIndex, ClockError> {
        self.value()
            .checked_add(1)
            .map(JocDispatchIndex::new)
            .ok_or(ClockError::ArithmeticOverflow)
    }
}
impl JocDispatchIndex {
    pub fn generated_writer(self) -> Result<JocGeneratedWriterIndex, ClockError> {
        self.value()
            .checked_sub(1)
            .map(JocGeneratedWriterIndex::new)
            .ok_or(ClockError::ArithmeticOverflow)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublishedConsumption {
    pub au: PublishedAuIndex,
    pub ordinary: OrdinaryPayloadWriterIndex,
    pub joc_popped: JocPoppedWriterIndex,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicationDisposition {
    Suppressed {
        joc_popped: Option<JocPoppedWriterIndex>,
    },
    Published(PublishedConsumption),
}
pub fn publication_for_source(s: CodecSourceIndex) -> Result<PublicationDisposition, ClockError> {
    match s.value() {
        0 => Ok(PublicationDisposition::Suppressed { joc_popped: None }),
        1 => Ok(PublicationDisposition::Suppressed {
            joc_popped: Some(JocPoppedWriterIndex::new(0)),
        }),
        v => {
            let j = v.checked_sub(2).ok_or(ClockError::ArithmeticOverflow)?;
            let popped = v.checked_sub(1).ok_or(ClockError::ArithmeticOverflow)?;
            Ok(PublicationDisposition::Published(PublishedConsumption {
                au: PublishedAuIndex::new(j),
                ordinary: OrdinaryPayloadWriterIndex::new(j),
                joc_popped: JocPoppedWriterIndex::new(popped),
            }))
        }
    }
}

#[cfg(test)]
mod pcm_tests {
    use super::*;

    #[test]
    fn fixed_pcm_coverage_tracks_real_samples_independently_of_the_coded_span() {
        for (samples, valid) in [
            (1, vec![1]),
            (1280, vec![1280]),
            (1281, vec![1280, 1]),
            (1535, vec![1280, 255]),
            (1536, vec![1280, 256]),
            (1537, vec![1280, 257]),
            (3072, vec![1280, 1536, 256]),
        ] {
            let timing = PcmPresentationTiming::new(samples).unwrap();
            let counts = pcm_programme_counts(AdmSampleCount::new(samples).unwrap()).unwrap();
            let (normal, _, total, sources, published, last_real) = counts.as_tuple();
            assert_eq!(normal, samples.div_ceil(1536));
            assert_eq!((normal - 1) * 1536 + last_real, samples);
            assert_eq!(published, valid.len() as u64);
            assert_eq!((total, sources), (published + 4, published + 2));
            let mut offset = 0;
            for (index, frames) in valid.into_iter().enumerate() {
                assert_eq!(timing.au_source_start(index as u64), offset);
                assert_eq!(timing.au_valid_samples(index as u64), frames);
                assert_eq!(
                    timing.au_skip_samples(index as u64),
                    if index == 0 { 256 } else { 0 }
                );
                offset += u64::from(frames);
            }
            assert_eq!(offset, samples);
            assert_eq!(timing.au_valid_samples(timing.published_aus()), 0);
        }
        assert_eq!(
            PcmPresentationTiming::new(u64::MAX),
            Err(ClockError::ArithmeticOverflow)
        );
        assert_eq!(
            PcmPresentationTiming::new(0),
            Err(ClockError::ZeroSampleCount)
        );
    }
}
