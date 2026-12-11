// pattern: Imperative Shell
//! Bounded native PCM streaming session with complete elementary access units.

use crate::pcm_stream_backend::PcmStreamBackend;
use jocforge_application::channel_pcm_source::{
    CallbackPhase, PCM_CODEC_DELAY_SAMPLES, PcmPresentationTiming,
};
pub use jocforge_application::channel_pcm_source::{
    ChannelLayout, SelectedDrcProfile, SpeakerRole,
};
pub use jocforge_application::meter_source_bridge::{CodecRateProfile, JocReconstructionLayout};
use std::{collections::VecDeque, fmt, sync::mpsc, thread};

const AU_FRAMES: usize = 1536;
const CACHED_DRAINS: u8 = 4;
const QUEUE_CAPACITY: usize = 2;

/// Live metadata is provided by the caller at session creation.
#[derive(Clone, Debug)]
pub struct PcmStreamConfig {
    pub channel_layout: ChannelLayout,
    pub channel_order: Option<Vec<SpeakerRole>>,
    pub sample_rate: u32,
    pub joc_layout: JocReconstructionLayout,
    pub codec_rate: CodecRateProfile,
    pub dialnorm: i8,
    pub line_drc: SelectedDrcProfile,
    pub rf_drc: SelectedDrcProfile,
}

/// One complete output packet, including all substreams selected by the profile.
#[derive(Debug)]
pub struct EncodedAccessUnit {
    pub bytes: Vec<u8>,
    /// Position of the first valid programme sample at the 48 kHz clock.
    pub pts_samples: u64,
    /// Leading codec delay samples to skip at the beginning of this AU.
    pub skip_samples: u32,
    pub valid_samples: u32,
    pub epoch: u64,
}

/// Pipeline timing in sample frames at 48 kHz. The first four values describe
/// encoder timing. The optional values record observations in this epoch.
/// Wall time, device buffers and frequency-dependent filter delays require
/// separate measurements of the host and playback path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PcmStreamLatency {
    /// Core alignment used by the presentation clock.
    pub codec_delay_samples: u32,
    /// Four pipeline callbacks between a complete input block and its coded AU.
    pub callback_lookahead_samples: u32,
    /// Input required to produce the first AU on a continuously supplied stream.
    pub first_live_au_input_frames: u32,
    /// Input beyond a live AU's valid programme end, including core alignment.
    pub steady_programme_lookahead_samples: u32,
    /// Accepted input when the first complete AU became available.
    pub first_au_produced_at_frames: Option<u64>,
    /// Accepted input when the host first retrieved a complete AU.
    pub first_au_pulled_at_frames: Option<u64>,
    /// True when the programme produced its first AU during the EOF drain.
    pub first_au_produced_after_finish: Option<bool>,
    /// Accepted frames minus the end of the latest AU produced before EOF.
    pub last_live_lookahead_frames: Option<u64>,
}

/// Pull again after supplying input or marking the end of the programme.
#[derive(Debug)]
pub enum PullResult {
    AccessUnit(EncodedAccessUnit),
    NeedInput,
    Finished,
}

/// A session error reports the number of complete packets already delivered in this epoch.
#[derive(Clone, Debug)]
pub struct PcmStreamError {
    pub delivered_aus: u64,
    message: String,
}

impl fmt::Display for PcmStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({} AUs delivered)", self.message, self.delivered_aus)
    }
}

impl std::error::Error for PcmStreamError {}

enum State {
    Open,
    Finishing { drains_left: u8, expected_aus: u64 },
    Finished,
    Retired(String),
}

/// Owns one partial PCM block and at most two pending complete access units.
pub struct PcmEncoderSession {
    config: PcmStreamConfig,
    epoch: u64,
    origin: u64,
    accepted_frames: u64,
    produced: u64,
    delivered: u64,
    first_ready: Option<(u64, bool)>,
    first_pull: Option<u64>,
    last_live_lookahead: Option<u64>,
    block: Vec<Vec<u32>>,
    buffered: usize,
    queue: VecDeque<EncodedAccessUnit>,
    worker: Option<EncoderWorker>,
    state: State,
}

impl PcmEncoderSession {
    /// Opens a live encoder for a stable native output layout.
    pub fn new(config: PcmStreamConfig) -> Result<Self, PcmStreamError> {
        if config.joc_layout == JocReconstructionLayout::Flat7x {
            return Err(PcmStreamError {
                delivered_aus: 0,
                message: "idx1 requires explicit Flat7x opt-in with new_experimental_flat7x".into(),
            });
        }
        Self::open_initial(config)
    }

    /// Opens the experimental idx1 Flat 7.1 pair with deployed-compatible EMDF signalling.
    pub fn new_experimental_flat7x(config: PcmStreamConfig) -> Result<Self, PcmStreamError> {
        if config.joc_layout != JocReconstructionLayout::Flat7x {
            return Err(PcmStreamError {
                delivered_aus: 0,
                message: "experimental Flat7x admission requires the idx1 reconstruction layout"
                    .into(),
            });
        }
        Self::open_initial(config)
    }

    fn open_initial(config: PcmStreamConfig) -> Result<Self, PcmStreamError> {
        Self::open(config, 0, 0).map_err(|message| PcmStreamError {
            delivered_aus: 0,
            message,
        })
    }

    fn open(config: PcmStreamConfig, epoch: u64, origin: u64) -> Result<Self, String> {
        if config.sample_rate != 48_000 || !(-31..=-1).contains(&config.dialnorm) {
            return Err(
                "live PCM requires 48000 Hz and an explicit dialnorm from -31 to -1 dB".into(),
            );
        }
        if [config.line_drc, config.rf_drc].contains(&SelectedDrcProfile::Speech) {
            return Err("speech DRC requires a programme measurement".into());
        }
        let channels = config.channel_layout.speakers().len();
        let worker = EncoderWorker::open(config.clone(), epoch)?;
        Ok(Self {
            config,
            epoch,
            origin,
            accepted_frames: 0,
            produced: 0,
            delivered: 0,
            first_ready: None,
            first_pull: None,
            last_live_lookahead: None,
            block: vec![vec![0; AU_FRAMES]; channels],
            buffered: 0,
            queue: VecDeque::with_capacity(QUEUE_CAPACITY),
            worker: Some(worker),
            state: State::Open,
        })
    }

    pub const fn epoch(&self) -> u64 {
        self.epoch
    }
    pub const fn accepted_frames(&self) -> u64 {
        self.accepted_frames
    }
    pub const fn delivered_aus(&self) -> u64 {
        self.delivered
    }
    pub const fn buffered_frames(&self) -> usize {
        self.buffered
    }
    pub fn queued_aus(&self) -> usize {
        self.queue.len()
    }

    pub fn latency(&self) -> PcmStreamLatency {
        let callback_lookahead_samples = u32::from(CACHED_DRAINS) * AU_FRAMES as u32;
        PcmStreamLatency {
            codec_delay_samples: PCM_CODEC_DELAY_SAMPLES,
            callback_lookahead_samples,
            first_live_au_input_frames: callback_lookahead_samples + AU_FRAMES as u32,
            steady_programme_lookahead_samples: callback_lookahead_samples
                + PCM_CODEC_DELAY_SAMPLES,
            first_au_produced_at_frames: self.first_ready.map(|(frames, _)| frames),
            first_au_pulled_at_frames: self.first_pull,
            first_au_produced_after_finish: self.first_ready.map(|(_, finished)| finished),
            last_live_lookahead_frames: self.last_live_lookahead,
        }
    }

    /// Returns the number of complete frames consumed. When the queue is full,
    /// pull an AU before retrying the unconsumed suffix.
    pub fn push_interleaved(&mut self, samples: &[f32]) -> Result<usize, PcmStreamError> {
        self.push(Input::Interleaved(samples))
    }

    /// The planes have the same length and follow the declared physical channel order.
    pub fn push_planar(&mut self, planes: &[&[f32]]) -> Result<usize, PcmStreamError> {
        self.push(Input::Planar(planes))
    }

    fn push(&mut self, input: Input<'_>) -> Result<usize, PcmStreamError> {
        if !matches!(self.state, State::Open) {
            return Err(self.state_error("PCM input has ended"));
        }
        let channels = self.block.len();
        let frames = input.frames(channels).map_err(|error| self.retire(error))?;
        let mut consumed = 0;
        while consumed < frames && self.queue.len() < QUEUE_CAPACITY {
            let take = (AU_FRAMES - self.buffered).min(frames - consumed);
            input
                .copy(&mut self.block, self.buffered, consumed, take)
                .map_err(|error| self.retire(error))?;
            self.accepted_frames = self
                .accepted_frames
                .checked_add(take as u64)
                .filter(|&count| self.origin.checked_add(count).is_some())
                .ok_or_else(|| self.retire("PCM sample clock overflow".into()))?;
            consumed += take;
            self.buffered += take;
            if self.buffered == AU_FRAMES {
                self.process(CallbackPhase::Normal)?;
            }
        }
        Ok(consumed)
    }

    /// Ends input once. Pull pads the partial source block and drains the codec
    /// through the last valid programme sample.
    pub fn finish(&mut self) -> Result<(), PcmStreamError> {
        if !matches!(self.state, State::Open) {
            return Err(self.state_error("PCM input already ended"));
        }
        if self.accepted_frames == 0 {
            self.worker.take();
            self.state = State::Finished;
        } else {
            let timing = self.presentation_timing()?;
            let expected_aus = timing.published_aus();
            let normal = self.accepted_frames.div_ceil(AU_FRAMES as u64);
            self.state = State::Finishing {
                drains_left: CACHED_DRAINS + u8::from(expected_aus > normal),
                expected_aus,
            };
        }
        Ok(())
    }

    pub fn pull(&mut self) -> Result<PullResult, PcmStreamError> {
        loop {
            if let Some(au) = self.queue.pop_front() {
                self.first_pull.get_or_insert(self.accepted_frames);
                self.delivered += 1;
                return Ok(PullResult::AccessUnit(au));
            }
            match self.state {
                State::Open => return Ok(PullResult::NeedInput),
                State::Finished => return Ok(PullResult::Finished),
                State::Retired(_) => return Err(self.state_error("stream ended")),
                State::Finishing { .. } if self.buffered != 0 => {
                    for row in &mut self.block {
                        row[self.buffered..].fill(0);
                    }
                    self.process(CallbackPhase::Normal)?;
                }
                State::Finishing {
                    drains_left,
                    expected_aus,
                } if drains_left != 0 => {
                    for row in &mut self.block {
                        row.fill(0);
                    }
                    self.process(CallbackPhase::CachedDrain)?;
                    self.state = State::Finishing {
                        drains_left: drains_left - 1,
                        expected_aus,
                    };
                }
                State::Finishing { expected_aus, .. } => {
                    if self.produced != expected_aus {
                        return Err(self.retire(format!(
                            "expected {expected_aus} access units, produced {}",
                            self.produced
                        )));
                    }
                    let Some(worker) = &self.worker else {
                        return Err(self.retire("finishing session has no worker".into()));
                    };
                    worker
                        .exchange(Command::Finish(expected_aus + 2, expected_aus))
                        .map_err(|error| self.retire(error))?;
                    self.worker.take();
                    self.state = State::Finished;
                }
            }
        }
    }

    fn process(&mut self, phase: CallbackPhase) -> Result<(), PcmStreamError> {
        let request = Command::Process(std::mem::take(&mut self.block), phase, self.buffered);
        let reply = self
            .worker
            .as_ref()
            .expect("active session has a worker")
            .exchange(request)
            .map_err(|error| self.retire(error))?;
        let Reply::Processed(block, au) = reply else {
            return Err(self.retire("unexpected encoder worker response".into()));
        };
        self.block = block;
        self.buffered = 0;
        if let Some(bytes) = au {
            let timing = self.presentation_timing()?;
            if bytes.is_empty() || self.produced >= timing.published_aus() {
                return Err(
                    self.retire("encoder produced an access unit outside the programme".into())
                );
            }
            let first_valid = timing.au_source_start(self.produced);
            let valid_samples = timing.au_valid_samples(self.produced);
            let live = matches!(self.state, State::Open);
            self.first_ready
                .get_or_insert((self.accepted_frames, !live));
            if live {
                self.last_live_lookahead =
                    Some(self.accepted_frames - first_valid - u64::from(valid_samples));
            }
            self.queue.push_back(EncodedAccessUnit {
                bytes,
                pts_samples: self.origin + first_valid,
                skip_samples: timing.au_skip_samples(self.produced),
                valid_samples,
                epoch: self.epoch,
            });
            self.produced += 1;
        }
        Ok(())
    }

    fn presentation_timing(&mut self) -> Result<PcmPresentationTiming, PcmStreamError> {
        PcmPresentationTiming::new(self.accepted_frames)
            .map_err(|error| self.retire(format!("PCM presentation clock: {error:?}")))
    }

    /// Cancels this epoch and discards queued output. Previously pulled AUs
    /// remain part of the host's delivered count.
    pub fn cancel(&mut self) {
        self.retire("PCM session cancelled".into());
    }

    /// Starts a cold epoch at sample zero using the original stream configuration.
    pub fn reset(&mut self) -> Result<(), PcmStreamError> {
        self.seek(0)
    }

    /// Starts a cold epoch at the caller's absolute 48 kHz sample position.
    pub fn seek(&mut self, position: u64) -> Result<(), PcmStreamError> {
        let epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| self.retire("PCM epoch overflow".into()))?;
        // Release the previous codec before creating its replacement. This
        // keeps the live memory bound independent of the number of seeks.
        self.cancel();
        *self =
            Self::open(self.config.clone(), epoch, position).map_err(|error| self.retire(error))?;
        Ok(())
    }

    fn state_error(&self, default_message: &str) -> PcmStreamError {
        let message = match &self.state {
            State::Retired(reason) => reason,
            _ => default_message,
        };
        PcmStreamError {
            delivered_aus: self.delivered,
            message: message.into(),
        }
    }

    fn retire(&mut self, message: String) -> PcmStreamError {
        self.worker.take();
        self.queue.clear();
        self.block.clear();
        self.buffered = 0;
        self.state = State::Retired(message);
        self.state_error("PCM session retired")
    }
}

#[derive(Clone, Copy)]
enum Input<'a> {
    Interleaved(&'a [f32]),
    Planar(&'a [&'a [f32]]),
}

impl Input<'_> {
    fn frames(&self, channels: usize) -> Result<usize, String> {
        match *self {
            Self::Interleaved(values) if values.len() % channels == 0 => {
                Ok(values.len() / channels)
            }
            Self::Planar(planes)
                if planes.len() == channels
                    && planes.iter().all(|p| p.len() == planes[0].len()) =>
            {
                Ok(planes[0].len())
            }
            _ => Err("expected complete PCM frames in the declared channel order".into()),
        }
    }

    fn copy(
        &self,
        block: &mut [Vec<u32>],
        offset: usize,
        first: usize,
        frames: usize,
    ) -> Result<(), String> {
        let channels = block.len();
        for (channel, row) in block.iter_mut().enumerate() {
            for (frame, destination) in row[offset..offset + frames].iter_mut().enumerate() {
                let sample = match *self {
                    Self::Interleaved(values) => values[(first + frame) * channels + channel],
                    Self::Planar(planes) => planes[channel][first + frame],
                };
                if !(-1.0..=1.0).contains(&sample) {
                    return Err("expected finite PCM samples in [-1, 1]".into());
                }
                *destination = sample.to_bits();
            }
        }
        Ok(())
    }
}

enum Command {
    Process(Vec<Vec<u32>>, CallbackPhase, usize),
    Finish(u64, u64),
}

enum Reply {
    Ready,
    Processed(Vec<Vec<u32>>, Option<Vec<u8>>),
    Finished,
}

/// Codec histories stay on a single large-stack thread. Each synchronous
/// exchange returns ownership of the same PCM block for the next callback.
struct EncoderWorker {
    commands: Option<mpsc::SyncSender<Command>>,
    replies: mpsc::Receiver<Result<Reply, String>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl EncoderWorker {
    fn open(config: PcmStreamConfig, epoch: u64) -> Result<Self, String> {
        let (commands, requests) = mpsc::sync_channel(0);
        let (responses, replies) = mpsc::sync_channel(0);
        let thread = thread::Builder::new()
            .name("jocforge-pcm-encoder".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                let mut backend = match PcmStreamBackend::new(&config, epoch) {
                    Ok(backend) => backend,
                    Err(error) => {
                        let _ = responses.send(Err(error));
                        return;
                    }
                };
                if responses.send(Ok(Reply::Ready)).is_err() {
                    return;
                }
                for request in requests {
                    let reply = match request {
                        Command::Process(block, phase, actual_samples) => backend
                            .process(&block, phase, actual_samples)
                            .map(|au| Reply::Processed(block, au)),
                        Command::Finish(sources, published) => {
                            backend.finish(sources, published).map(|()| Reply::Finished)
                        }
                    };
                    let done = !matches!(reply, Ok(Reply::Processed(..)));
                    if responses.send(reply).is_err() || done {
                        return;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        let worker = Self {
            commands: Some(commands),
            replies,
            thread: Some(thread),
        };
        worker.receive()?;
        Ok(worker)
    }

    fn receive(&self) -> Result<Reply, String> {
        self.replies
            .recv()
            .map_err(|_| "PCM encoder worker stopped".to_owned())?
    }

    fn exchange(&self, command: Command) -> Result<Reply, String> {
        self.commands
            .as_ref()
            .expect("worker owns its sender")
            .send(command)
            .map_err(|_| "PCM encoder worker stopped".to_owned())?;
        self.receive()
    }
}

impl Drop for EncoderWorker {
    fn drop(&mut self) {
        self.commands.take();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
