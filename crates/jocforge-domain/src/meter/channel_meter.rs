// pattern: Functional Core
//! Offline loudness of fixed speaker scenes rendered through the programme's 5.1 meter.

use std::{collections::VecDeque, error::Error, fmt, sync::Arc};

use sha2::{Digest, Sha256};

use super::{
    direct_provider_inventory::MeterDirectProviderInventory,
    lfe_delay_ring::MeterFrontendCallbackInput,
    measurement_dependents::{
        MeasurementDependentOwnerInputs, prepare_measurement_dependent_owner_inputs,
    },
    object_renderer::ObjectRenderCallbackGeneration,
    owner::MeterOwnerStateReference,
    prepared_job_identity::PreparedJobInputIdentity,
    sample_block_queue::{MeterCallbackPhase, MeterSampleCount, MeterSourceSampleCount},
    shared_gain_delay::SharedGainDelayParameters,
    source_frame::{MeterSourcePosition, MeterSourceReadIndex},
    standalone_root::{
        MeterKFilterExponentState, MeterProviderIdentity, MeterProviderSet,
        MeterRootCallbackProgress, MeterSourceOwnerId, StandaloneMeterIdentity,
        StandaloneMeterRoot,
    },
};
use crate::{
    frontend::channel_scene::ChannelRoute,
    spatial::window_q15_provider::ValidatedWindowQ15Provider,
    transaction::{AttemptId, ProgrammeId},
};

/// Identifier for static speaker controls, OAR rendering and BS.1770-4 with dialogue gating off.
pub const FIXED_SCENE_METER_METHOD: &str = "fixed-scene-oar-5.1-v1";
const CALLBACK_FRAMES: usize = 1536;
const REGULAR_SOURCES: usize = 15;
// The meter discards two upstream callbacks plus one 32-sample gain-delay block.
// Its direct LFE ring already supplies the two-callback part for the LFE lane.
const REGULAR_DELAY_CALLBACKS: usize = 2;

#[derive(Debug)]
pub struct ChannelMeterError(String);

impl fmt::Display for ChannelMeterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for ChannelMeterError {}

fn stage_error(stage: &str, source: impl fmt::Debug) -> ChannelMeterError {
    ChannelMeterError(format!("{stage}: {source:?}"))
}

/// Finalized programme measurement, with exact source extent and the meter's actual gate count.
pub struct FixedLayoutMeasurement {
    meter_reference: MeterOwnerStateReference,
    dependents: MeasurementDependentOwnerInputs,
    source_frames: u64,
    absolute_gate_blocks: u32,
}

impl FixedLayoutMeasurement {
    pub const fn meter_reference(&self) -> &MeterOwnerStateReference {
        &self.meter_reference
    }
    pub const fn dependents(&self) -> &MeasurementDependentOwnerInputs {
        &self.dependents
    }
    pub const fn source_frames(&self) -> u64 {
        self.source_frames
    }
    /// Zero means programme loudness was below the gate or too short for a gated result.
    pub const fn absolute_gate_blocks(&self) -> u32 {
        self.absolute_gate_blocks
    }
    pub fn into_parts(self) -> (MeterOwnerStateReference, MeasurementDependentOwnerInputs) {
        (self.meter_reference, self.dependents)
    }
}

/// Incremental first pass over normalized, physically ordered fixed-layout PCM samples.
pub struct FixedLayoutMeter {
    identity: Arc<PreparedJobInputIdentity>,
    root: StandaloneMeterRoot,
    // P15 target order is independent of the physical PCM order.
    regular_inputs: Vec<(usize, usize)>,
    lfe_input: Option<usize>,
    controls: Vec<Vec<u32>>,
    regular_delay: VecDeque<Vec<Vec<u32>>>,
    pending: Vec<f32>,
    received: u64,
    channels: usize,
    failed: bool,
}

impl FixedLayoutMeter {
    pub fn new(
        programme: ProgrammeId,
        attempt: AttemptId,
        identity: Arc<PreparedJobInputIdentity>,
        direct: &MeterDirectProviderInventory,
        window: &ValidatedWindowQ15Provider,
    ) -> Result<Self, ChannelMeterError> {
        let source = identity
            .pcm_provenance()
            .ok_or_else(|| ChannelMeterError("PCM source identity required".into()))?;
        let channels = source.scene().channels().len();
        let extent = MeterSourceSampleCount::new(source.source_samples())
            .map_err(|e| stage_error("PCM extent", e))?;
        let mut regular_inputs = Vec::new();
        let mut lfe_input = None;
        let mut controls = vec![vec![1, 0, 3, 2, 0, 0, 0, 0, 0, 0, 0, 0, 1]; REGULAR_SOURCES];
        for (physical, channel) in source.scene().channels().iter().enumerate() {
            let position = match channel.route() {
                ChannelRoute::Bed { xyz, .. } | ChannelRoute::StaticObject { xyz, .. } => xyz,
                ChannelRoute::DirectLfe => {
                    lfe_input = Some(physical);
                    continue;
                }
            };
            let slot = channel.speaker().target_slot().ok_or_else(|| {
                ChannelMeterError("regular meter point lacks a spatial target".into())
            })?;
            regular_inputs.push((slot, physical));
            let [x, y, z] = position;
            controls[slot] = vec![
                0,
                0,
                3,
                2,
                0,
                x.to_bits(),
                y.to_bits(),
                z.to_bits(),
                0,
                0,
                0,
                0,
                1,
            ];
        }
        let provider_hashes = [
            ("meter-direct-inventory", *direct.approved_manifest_sha256()),
            (
                "receiver-window",
                window.receipt().provider_file_sha256().to_bytes(),
            ),
        ];
        let mut digest = Sha256::new();
        digest.update(FIXED_SCENE_METER_METHOD.as_bytes());
        let mut providers = Vec::with_capacity(provider_hashes.len());
        for (name, hash) in provider_hashes {
            digest.update(name.as_bytes());
            digest.update(hash);
            providers.push(
                MeterProviderIdentity::new(name, hash)
                    .map_err(|e| stage_error("meter provider", e))?,
            );
        }
        let provider_set = MeterProviderSet::new(digest.finalize().into(), providers)
            .map_err(|e| stage_error("meter provider set", e))?;
        let gain = SharedGainDelayParameters::from_approved_direct_parameters(
            direct.shared_dv32_parameters(),
            window,
        )
        .map_err(|e| stage_error("meter gain delay", e))?;
        let root = StandaloneMeterRoot::cold_selected_with_post_render_parameters(
            StandaloneMeterIdentity::for_fixed_pcm(programme, attempt, &identity)
                .map_err(|e| stage_error("meter identity", e))?,
            extent.with_complete_pcm_tail(),
            MeterSourceOwnerId::new(FIXED_SCENE_METER_METHOD)
                .map_err(|e| stage_error("meter owner", e))?,
            provider_set,
            MeterKFilterExponentState::new([0; 6]),
            gain,
            direct.k_matrix().clone(),
            direct.post_render_parameters(),
        )
        .map_err(|e| stage_error("cold PCM meter", e))?;
        Ok(Self {
            identity,
            root,
            regular_inputs,
            lfe_input,
            controls,
            regular_delay: (0..REGULAR_DELAY_CALLBACKS)
                .map(|_| silent_rows())
                .collect(),
            pending: Vec::with_capacity(CALLBACK_FRAMES * channels),
            received: 0,
            channels,
            failed: false,
        })
    }

    /// Consumes complete interleaved sample frames, retaining at most one partial callback.
    pub fn push_interleaved(&mut self, mut samples: &[f32]) -> Result<(), ChannelMeterError> {
        if self.failed {
            return Err(ChannelMeterError(
                "PCM meter attempt previously failed".into(),
            ));
        }
        if !samples.len().is_multiple_of(self.channels)
            || samples.iter().any(|x| !(-1.0..=1.0).contains(x))
        {
            return Err(ChannelMeterError(
                "PCM meter needs channel-aligned samples in [-1, 1]".into(),
            ));
        }
        let incoming = u64::try_from(samples.len() / self.channels)
            .map_err(|e| stage_error("sample count", e))?;
        let total = self
            .received
            .checked_add(incoming)
            .filter(|&n| n <= self.root.source_samples().value())
            .ok_or_else(|| {
                ChannelMeterError("PCM meter input exceeds the declared extent".into())
            })?;
        let block_samples = self.channels * CALLBACK_FRAMES;
        while !samples.is_empty() {
            let take = samples.len().min(block_samples - self.pending.len());
            self.pending.extend_from_slice(&samples[..take]);
            samples = &samples[take..];
            if self.pending.len() == block_samples
                && let Err(e) = self.advance(MeterCallbackPhase::NormalSource)
            {
                self.failed = true;
                return Err(e);
            }
        }
        self.received = total;
        Ok(())
    }

    /// Measures the last partial callback and drains the actual meter before binding metadata.
    pub fn finish(mut self) -> Result<FixedLayoutMeasurement, ChannelMeterError> {
        if self.failed || self.received != self.root.source_samples().value() {
            return Err(ChannelMeterError(
                "PCM meter requires its complete admitted source".into(),
            ));
        }
        if !self.pending.is_empty() {
            self.advance(MeterCallbackPhase::NormalSource)?;
        }
        for _ in 0..self.root.schedule().zero_drains().value() {
            self.advance(MeterCallbackPhase::ZeroInputDrain)?;
        }
        let terminal = self
            .root
            .prepare_measurement_receipt_proposal()
            .map_err(|e| stage_error("finalize PCM meter", e))?;
        let meter_reference = MeterOwnerStateReference::from_root(&self.root)
            .map_err(|e| stage_error("PCM terminal state", e))?;
        let dependents =
            prepare_measurement_dependent_owner_inputs(terminal.receipt(), &self.identity)
                .map_err(|e| stage_error("PCM measurement dependents", e))?;
        Ok(FixedLayoutMeasurement {
            meter_reference,
            dependents,
            source_frames: self.received,
            absolute_gate_blocks: self
                .root
                .prepass()
                .post_render_state()
                .integrated_meter()
                .absolute_count(),
        })
    }

    fn advance(&mut self, phase: MeterCallbackPhase) -> Result<(), ChannelMeterError> {
        let actual = self.pending.len() / self.channels;
        let mut current_regular = silent_rows();
        for &(slot, physical) in &self.regular_inputs {
            let row = &mut current_regular[slot];
            for (dst, frame) in row.iter_mut().zip(self.pending.chunks_exact(self.channels)) {
                *dst = frame[physical].to_bits();
            }
        }
        let mut current_lfe = vec![0; CALLBACK_FRAMES];
        if let Some(physical) = self.lfe_input {
            for (dst, frame) in current_lfe
                .iter_mut()
                .zip(self.pending.chunks_exact(self.channels))
            {
                *dst = frame[physical].to_bits();
            }
        }
        let regular = self
            .regular_delay
            .pop_front()
            .expect("two regular callbacks held for meter latency");
        self.regular_delay.push_back(current_regular);
        let index = self.root.meter_callback_index();
        let generation = ObjectRenderCallbackGeneration::try_new(index.value() + 1)
            .map_err(|e| stage_error("PCM meter generation", e))?;
        let input = MeterFrontendCallbackInput::new(
            index,
            generation,
            phase,
            current_lfe,
            regular,
            self.controls.clone(),
        );
        let read = self.root.source_read_index();
        let cursor = self.root.source_cursor();
        let progress = MeterRootCallbackProgress::new(
            index,
            cursor,
            MeterSourcePosition::new(cursor.value() + actual as u64),
            read,
            MeterSourceReadIndex::new(
                read.value() + u64::from(phase == MeterCallbackPhase::NormalSource),
            ),
            MeterSampleCount::new(actual as u64),
            MeterKFilterExponentState::new(*self.root.k_filter_exponents_i32_by_channel()),
        );
        let candidate = self
            .root
            .prepare_callback(input, progress)
            .map_err(|e| stage_error("PCM meter callback", e))?;
        self.root = candidate.into_parts().0;
        self.pending.clear();
        Ok(())
    }
}

fn silent_rows() -> Vec<Vec<u32>> {
    vec![vec![0; CALLBACK_FRAMES]; REGULAR_SOURCES]
}
