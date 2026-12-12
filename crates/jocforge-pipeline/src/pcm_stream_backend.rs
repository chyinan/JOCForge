// pattern: Imperative Shell
//! Drives real JOC owner transactions for one live PCM epoch.

use crate::{
    encode_request::{JocObjectCount, fresh_run_identity},
    fixed_channel_carriers::FixedChannelCarrierDelay,
    meter_prepass::unpack_provider_supplements,
    pcm_stream::PcmStreamConfig,
    selected_spatial_callback_providers::{
        SelectedMainSpatialCallbackProviders,
        load_selected_main_spatial_callback_providers_for_profile,
    },
};
use jocforge_application::{
    ProgrammeId,
    channel_pcm_source::{
        AdmSampleCount, CallbackPhase, ChannelScene, FixedChannelRenderer, StreamPcmSources,
        SurroundHeightTrim, pcm_programme_counts,
    },
    drc_source_bridge::CallbackLineageIdentity,
    independent_meter_callback::{CallbackTransactionId, generate_selected_spatial_math_geometry},
    meter_finalization_bridge::PreparedJobInputIdentity,
    meter_source_bridge::{EmdfCarriageProfile, EncodingProfile, resolve_selected_profile},
    output_publication::AttemptId,
    reader_eof_callback::{
        ReaderEofMachine, stage_reader_eof_cached_drain, stage_reader_eof_fixed_pcm_callback,
    },
};
use jocforge_io::pcm::frontend_pcm_source::{FrontendCallbackIndex, NormalCallbackCount};
use std::sync::Arc;

pub(crate) struct PcmStreamBackend {
    scene: ChannelScene,
    programme: ProgrammeId,
    attempt: AttemptId,
    providers: SelectedMainSpatialCallbackProviders,
    renderer: FixedChannelRenderer,
    sources: StreamPcmSources,
    paired_layout: Option<jocforge_application::meter_source_bridge::JocReconstructionLayout>,
    carrier_delay: FixedChannelCarrierDelay,
    reader: ReaderEofMachine,
    next_callback: u32,
}

impl PcmStreamBackend {
    pub(crate) fn new(config: &PcmStreamConfig, epoch: u64) -> Result<Self, String> {
        let run = fresh_run_identity().map_err(|e| e.to_string())?;
        let scene = ChannelScene::new(
            config.channel_layout,
            config
                .channel_order
                .as_deref()
                .unwrap_or_else(|| config.channel_layout.speakers()),
        )
        .map_err(|e| e.to_string())?;
        let identity = Arc::new(
            PreparedJobInputIdentity::for_pcm_stream(
                run.programme.clone(),
                run.attempt,
                epoch,
                &scene,
                config.dialnorm,
                [config.line_drc, config.rf_drc],
            )
            .map_err(|e| format!("live input: {e:?}"))?,
        );
        let carriage = EmdfCarriageProfile::DeployedCompat;
        let spatial = EncodingProfile::selected_with_rate_and_carriage(config.codec_rate, carriage);
        let profile = resolve_selected_profile(
            &EncodingProfile::selected_with_rate_and_carriage_and_joc_reconstruction_layout(
                config.codec_rate,
                carriage,
                config.joc_layout,
            ),
        )
        .map_err(|e| format!("live profile: {e:?}"))?;
        let assets = unpack_provider_supplements().map_err(|e| e.to_string())?;
        let tree = assets.tree();
        let providers = load_selected_main_spatial_callback_providers_for_profile(
            tree.child("ADM-F03W-APPROVED-PROVIDER-BUNDLE-V1"),
            tree.child("F01B-F03W-COLD-STATE-ASSETS-V1"),
            tree.child("METER-APPROVED-PARAMETER-ASSETS-V1"),
            tree.child("F04-RECEIVER-APPROVED-PARAMETERS-V1"),
            generate_selected_spatial_math_geometry()
                .map_err(|e| format!("spatial geometry: {e:?}"))?,
            spatial,
        )
        .map_err(|e| format!("spatial providers: {e:?}"))?;
        let renderer = FixedChannelRenderer::new(
            scene.clone(),
            spatial,
            jocforge_application::channel_pcm_source::FixedChannelInputIdentity::StreamEpoch {
                declaration_sha256: identity.resource().input_sha256(),
                epoch,
            },
            SurroundHeightTrim::UNITY,
            JocObjectCount::Fifteen,
            config.joc_layout.default_emdf_signalling() == EmdfCarriageProfile::EtsiEmdf,
        )
        .map_err(|e| format!("spatial renderer: {e:?}"))?;
        let sources = StreamPcmSources::new(run.programme.clone(), run.attempt, identity, profile)?;
        Ok(Self {
            scene,
            programme: run.programme,
            attempt: run.attempt,
            providers,
            renderer,
            sources,
            reader: ReaderEofMachine::cold(),
            next_callback: 0,
            paired_layout: config
                .joc_layout
                .uses_seven_carriers()
                .then_some(config.joc_layout),
            carrier_delay: FixedChannelCarrierDelay::default(),
        })
    }

    pub(crate) fn process(
        &mut self,
        pcm: &[Vec<u32>],
        phase: CallbackPhase,
        actual_samples: usize,
    ) -> Result<Option<Vec<u8>>, String> {
        let committed = self.reader.committed();
        let index = FrontendCallbackIndex::new(self.next_callback);
        let tx = CallbackTransactionId::new(&format!("pcm-callback-{}", index.value()))
            .map_err(|e| format!("{e:?}"))?;
        let candidate = match phase {
            CallbackPhase::Normal => Some(stage_reader_eof_fixed_pcm_callback(
                &self.reader,
                &self.scene,
                index,
                u32::try_from(actual_samples).map_err(|_| "PCM span overflow")?,
                pcm,
                tx,
            )),
            CallbackPhase::CachedDrain
                if actual_samples == 0 && committed.remaining_cached_drains() != 0 =>
            {
                Some(stage_reader_eof_cached_drain(
                    &self.reader,
                    index,
                    committed.normal_callbacks(),
                    tx,
                ))
            }
            CallbackPhase::CachedDrain if actual_samples == 0 => {
                let count = AdmSampleCount::new(committed.source_cursor_samples())
                    .map_err(|e| format!("{e:?}"))?;
                let callbacks = pcm_programme_counts(count)
                    .map_err(|e| format!("{e:?}"))?
                    .as_tuple()
                    .2;
                if index != committed.callback_index() || u64::from(index.value()) + 1 != callbacks
                {
                    return Err("unexpected codec overlap drain".into());
                }
                None
            }
            _ => return Err("invalid live PCM drain phase or extent".into()),
        }
        .transpose()
        .map_err(|e| format!("live reader: {e:?}"))?;
        let lineage = CallbackLineageIdentity::new(self.programme.clone(), self.attempt, index);
        let mix = self
            .paired_layout
            .map(|layout| self.carrier_delay.render(layout, &self.scene, pcm))
            .transpose()?;
        let frame = self
            .renderer
            .stage(lineage, phase, pcm, self.providers.spatial_audio())
            .map_err(|e| format!("live spatial callback: {e:?}"))?;
        if frame.is_some() != (index.value() >= 2) {
            return Err("live source generation mismatch".into());
        }
        let output = match (frame, mix.as_ref()) {
            (Some(frame), Some(mix)) => {
                let accepted = committed
                    .source_cursor_samples()
                    .checked_add(actual_samples as u64)
                    .ok_or("source extent overflow")?;
                let extent = jocforge_application::source_frame_bridge::Flat7xD0PcmSourceExtent::for_programme_audio(frame.projection().source_index(),index,accepted)
                    .map_err(|e|format!("live carrier source extent: {e:?}"))?;
                self.sources.encode_pair(
                    frame.projection(),
                    frame.reader_receipt(),
                    self.providers.spatial_audio().qmf_receiver_functional(),
                    jocforge_application::channel_pcm_source::ChannelPairInput {
                        mix,
                        extent,
                        fft: self.providers.spatial_audio().qmf_mathematical_fft(),
                    },
                    crate::source_execution::stage_live_pair,
                )?
            }
            (Some(frame), None) => self.sources.encode(
                frame.projection(),
                frame.reader_receipt(),
                self.providers.spatial_audio().qmf_receiver_functional(),
            )?,
            (None, _) => None,
        };
        if let Some(candidate) = candidate {
            self.reader = candidate.into_parts().0;
        }
        self.next_callback = self
            .next_callback
            .checked_add(1)
            .ok_or("callback clock overflow")?;
        Ok(output)
    }

    pub(crate) fn finish(&mut self, sources: u64, published: u64) -> Result<(), String> {
        let eof = self.reader.committed();
        let count = AdmSampleCount::new(eof.source_cursor_samples())
            .map_err(|e| format!("live source extent: {e:?}"))?;
        let (normal, _, callbacks, expected_sources, expected_published, _) =
            pcm_programme_counts(count)
                .map_err(|e| format!("live coverage: {e:?}"))?
                .as_tuple();
        if eof.remaining_cached_drains() != 0
            || eof.normal_callbacks() != NormalCallbackCount::new(normal)
            || u64::from(self.next_callback) != callbacks
            || expected_sources != sources
            || expected_published != published
        {
            return Err("live reader clocks did not reach EOF".into());
        }
        self.sources.finish(sources, published)
    }
}
