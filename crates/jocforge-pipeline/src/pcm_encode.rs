// pattern: Imperative Shell
//! Two-pass file encoding of a declared fixed speaker layout.

use std::{
    fmt,
    fs::File,
    io::{self, Seek},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    channel_meter::fixed_layout_meter,
    encode_request::{EncodeEvent, EncodePhase, EventObserver},
    encode_request::{FileEncodeOptions, fresh_run_identity},
    fixed_channel_carriers::FixedChannelCarrierDelay,
    meter_prepass::unpack_provider_supplements,
    output_publication::{
        ProgrammeOutputStaging, capture_flat7x_experimental_candidate, finalize_output,
        stage_source_frame_output, stage_source_frame_output_with_d0_history,
    },
    selected_spatial_callback_providers::load_selected_main_spatial_callback_providers_for_profile,
    source_execution::{PublishedPairInput, stage_published_pair},
};
pub use jocforge_application::channel_pcm_source::{ChannelLayout, SpeakerRole};
use jocforge_application::{
    channel_pcm_source::{
        AdmSampleCount, CallbackPhase, ChannelPairInput, ChannelPcmOutputRoute, ChannelPcmSources,
        FixedChannelRenderer, PreparedInputResourceIdentity, PreparedPcmProvenance,
        SelectedDrcProfile, SurroundHeightTrim, pcm_programme_counts,
    },
    drc_source_bridge::CallbackLineageIdentity,
    independent_meter_callback::{CallbackTransactionId, generate_selected_spatial_math_geometry},
    meter_finalization_bridge::PreparedJobInputIdentity,
    meter_source_bridge::{
        CodecRateProfile, EmdfCarriageProfile, EncodingProfile, JocReconstructionLayout,
        resolve_selected_profile,
    },
    output_publication::{
        admit_pcm_f15_plan, prepare_output_source_for_flat7x_suppressed,
        prepare_pcm_output_source_from_candidate,
    },
    reader_eof_callback::{
        ReaderEofMachine, stage_reader_eof_cached_drain, stage_reader_eof_fixed_pcm_callback,
    },
    source_frame_bridge::Flat7xD0PcmSourceExtent,
};
pub use jocforge_io::pcm::fixed_layout::PcmSampleFormat;
use jocforge_io::pcm::{
    fixed_layout::{PcmReader, pcm_resource_sha256_with_check},
    frontend_pcm_source::{FrontendCallbackIndex, NormalCallbackCount},
};
use sha2::{Digest, Sha256};

/// The input storage format and speaker layout are independent of the output reconstruction layout.
#[derive(Clone, Debug)]
pub struct PcmFileRequest {
    pub input: PathBuf,
    pub output: PathBuf,
    pub channel_layout: Option<ChannelLayout>,
    pub channel_order: Option<Vec<SpeakerRole>>,
    pub input_format: Option<PcmSampleFormat>,
    pub sample_rate: Option<u32>,
    pub joc_layout: JocReconstructionLayout,
    pub codec_rate: CodecRateProfile,
    pub options: FileEncodeOptions,
}

#[derive(Debug)]
pub enum PcmEncodeError {
    Cancelled,
    Encoding(String),
}

impl fmt::Display for PcmEncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("PCM encode cancelled"),
            Self::Encoding(detail) => f.write_str(detail),
        }
    }
}
impl std::error::Error for PcmEncodeError {}

fn stage<T: fmt::Debug>(name: &'static str) -> impl FnOnce(T) -> PcmEncodeError {
    move |error| PcmEncodeError::Encoding(format!("{name}: {error:?}"))
}

impl PcmFileRequest {
    /// A 48 kHz WAVE file, measured with BS.1770-4, encoded as a 1024 kbps idx3 elementary stream.
    pub fn wave(
        input: impl Into<PathBuf>,
        output: impl Into<PathBuf>,
        channel_layout: ChannelLayout,
    ) -> Self {
        Self {
            input: input.into(),
            output: output.into(),
            channel_layout: Some(channel_layout),
            channel_order: None,
            input_format: None,
            sample_rate: None,
            joc_layout: JocReconstructionLayout::ExistingSelectedFivePointOne,
            codec_rate: CodecRateProfile::Kbps1024,
            options: FileEncodeOptions {
                dialogue_intelligence: false,
                ..FileEncodeOptions::default()
            },
        }
    }

    /// A headerless, interleaved, 48 kHz input in the documented order for this layout.
    pub fn raw(
        input: impl Into<PathBuf>,
        output: impl Into<PathBuf>,
        channel_layout: ChannelLayout,
        format: PcmSampleFormat,
    ) -> Self {
        Self {
            input_format: Some(format),
            sample_rate: Some(48_000),
            ..Self::wave(input, output, channel_layout)
        }
    }

    fn reader<'a>(&self, file: &'a mut File) -> io::Result<PcmReader<&'a mut File>> {
        file.rewind()?;
        match (self.input_format, self.sample_rate) {
            (Some(format), Some(rate)) => {
                let layout = self.channel_layout.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "raw PCM requires an explicit channel layout",
                    )
                })?;
                PcmReader::raw(
                    file,
                    format,
                    rate,
                    layout,
                    self.channel_order
                        .as_deref()
                        .unwrap_or_else(|| layout.speakers()),
                )
            }
            (None, None | Some(48_000)) => PcmReader::wave_with_layout(
                file,
                self.channel_layout,
                self.channel_order.as_deref(),
            ),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "raw PCM needs a sample rate; WAVE selects its own rate",
            )),
        }
    }

    fn drc_profiles(&self) -> Result<[SelectedDrcProfile; 2], PcmEncodeError> {
        let options = &self.options;
        let defaults = FileEncodeOptions::default();
        if options.surround_ex != defaults.surround_ex
            || options.height_trim_5_1 != defaults.height_trim_5_1
            || options.surround_trim_5_1 != defaults.surround_trim_5_1
            || options.metering_mode != "1770-4"
            || options.dialogue_intelligence
            || options.speech_threshold != defaults.speech_threshold
            || options.preferred_downmix_mode != defaults.preferred_downmix_mode
            || options.loro_center_mix_level != defaults.loro_center_mix_level
            || options.loro_surround_mix_level != defaults.loro_surround_mix_level
            || options.ltrt_center_mix_level != defaults.ltrt_center_mix_level
            || options.ltrt_surround_mix_level != defaults.ltrt_surround_mix_level
        {
            return Err(PcmEncodeError::Encoding(
                "unsupported fixed PCM metadata or render options".into(),
            ));
        }
        let parse = |name: &str| {
            SelectedDrcProfile::from_xml_value(name)
                .filter(|profile| *profile != SelectedDrcProfile::Speech)
                .ok_or_else(|| {
                    PcmEncodeError::Encoding(format!("unsupported fixed PCM DRC profile {name}"))
                })
        };
        Ok([
            parse(&options.line_mode_drc_profile)?,
            parse(&options.rf_mode_drc_profile)?,
        ])
    }
}

/// Measures a seekable source, encodes it through the JOC owners and publishes at verified EOF.
pub fn encode_pcm_file(request: &PcmFileRequest) -> Result<(), PcmEncodeError> {
    encode_pcm_file_with_events(request, None, &AtomicBool::new(false))
}

/// Encodes a file and reports completed metering and encoding callbacks.
/// A cancelled attempt discards its private output before publication.
pub fn encode_pcm_file_with_events(
    request: &PcmFileRequest,
    events: Option<EventObserver<'_>>,
    cancelled: &AtomicBool,
) -> Result<(), PcmEncodeError> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("jocforge-fixed-pcm".into())
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || encode_file(request, events, cancelled))
            .map_err(stage("PCM worker"))?
            .join()
            .map_err(|_| PcmEncodeError::Encoding("PCM worker panicked".into()))?
    })
}

fn digest_pcm(digest: &mut Sha256, samples: &[f32]) {
    for sample in samples {
        digest.update(sample.to_le_bytes());
    }
}

fn encode_file(
    request: &PcmFileRequest,
    events: Option<EventObserver<'_>>,
    cancelled: &AtomicBool,
) -> Result<(), PcmEncodeError> {
    let check_cancelled = || {
        if cancelled.load(Ordering::Relaxed) {
            Err(PcmEncodeError::Cancelled)
        } else {
            Ok(())
        }
    };
    let hash_file = |file: &mut File| {
        pcm_resource_sha256_with_check(file, || check_cancelled().map_err(io::Error::other))
            .map_err(|e| {
                if cancelled.load(Ordering::Relaxed) {
                    PcmEncodeError::Cancelled
                } else {
                    stage("PCM source identity")(e)
                }
            })
    };
    let report = |phase, done, total| {
        if let Some(observer) = events {
            observer(EncodeEvent::Progress(phase, done, total));
        }
        check_cancelled()
    };
    check_cancelled()?;
    let profiles = request.drc_profiles()?;
    let paired = request.joc_layout.uses_seven_carriers();
    if request
        .output
        .try_exists()
        .map_err(stage("output metadata"))?
    {
        return Err(PcmEncodeError::Encoding("output already exists".into()));
    }
    let dimensions = EncodingProfile::selected_with_rate_and_carriage_and_joc_reconstruction_layout(
        request.codec_rate,
        EmdfCarriageProfile::DeployedCompat,
        request.joc_layout,
    );
    let resolved = resolve_selected_profile(&dimensions).map_err(stage("output profile"))?;
    let mut file = File::open(&request.input).map_err(stage("opening PCM input"))?;
    let resource_bytes = file.metadata().map_err(stage("PCM source length"))?.len();
    let input_sha = hash_file(&mut file)?;
    let mut reader = request.reader(&mut file).map_err(stage("PCM format"))?;
    let scene = reader.scene().clone();
    scene
        .validate_object_count(request.options.joc_objects)
        .map_err(stage("PCM object capacity"))?;
    let width = scene.order().len();
    let count = reader
        .frame_count()
        .unwrap_or_else(|| resource_bytes / (width * reader.format().bytes_per_sample()) as u64);
    let provenance = PreparedPcmProvenance::new(
        scene.clone(),
        reader.container(),
        reader.format(),
        reader.valid_bits(),
        count,
    )
    .map_err(stage("PCM extent"))?;
    let identity = Arc::new(
        PreparedJobInputIdentity::for_pcm_with_dialnorm(
            PreparedInputResourceIdentity::new(input_sha, resource_bytes),
            provenance,
            profiles[0],
            profiles[1],
            request.options.custom_dialnorm,
        )
        .map_err(stage("PCM input admission"))?,
    );
    let (normal, _, callbacks, _, _, last) =
        pcm_programme_counts(AdmSampleCount::new(count).map_err(stage("source clock"))?)
            .map_err(stage("programme clock"))?
            .as_tuple();
    u32::try_from(callbacks).map_err(stage("callback clock extent"))?;
    let run = fresh_run_identity().map_err(stage("PCM attempt"))?;
    let absolute_output = std::path::absolute(&request.output).map_err(stage("PCM output path"))?;
    if request.joc_layout == JocReconstructionLayout::Flat7x {
        crate::encode_request::validate_flat7x_experimental_candidate_path(&absolute_output)
            .map_err(stage("experimental Flat7x output"))?;
    }
    let pair_stage =
        if paired {
            Some(
                tempfile::tempdir_in(absolute_output.parent().ok_or_else(|| {
                    PcmEncodeError::Encoding("PCM output directory required".into())
                })?)
                .map_err(stage("pair staging directory"))?,
            )
        } else {
            None
        };
    let candidate_path = pair_stage
        .as_ref()
        .map(|stage| stage.path().join("programme.candidate.ec3"));
    let destination = candidate_path
        .as_ref()
        .unwrap_or(&absolute_output)
        .to_str()
        .ok_or_else(|| PcmEncodeError::Encoding("UTF-8 output path required".into()))?;
    let plan = admit_pcm_f15_plan(
        &run.programme,
        &identity,
        resolved,
        run.attempt,
        &run.staging_owner,
        destination,
    )
    .map_err(stage("PCM F15 admission"))?;
    let mut meter = fixed_layout_meter(run.programme.clone(), run.attempt, Arc::clone(&identity))
        .map_err(PcmEncodeError::Encoding)?;
    let mut measured_pcm = Sha256::new();
    let mut measured_callbacks = 0;
    report(EncodePhase::Metering, 0, normal)?;
    loop {
        check_cancelled()?;
        let data = reader.read_frames(1536).map_err(stage("meter input"))?;
        if data.is_empty() {
            break;
        }
        digest_pcm(&mut measured_pcm, &data);
        meter
            .push_interleaved(&data)
            .map_err(stage("PCM measurement"))?;
        measured_callbacks += 1;
        report(EncodePhase::Metering, measured_callbacks, normal)?;
    }
    let (meter_reference, measurement) = meter.finish().map_err(stage("meter EOF"))?.into_parts();
    if meter_reference.generation().value() != normal + measurement.receipt().zero_drains()
        || meter_reference.state_sha256() != measurement.receipt().meter_terminal_sha256()
    {
        return Err(PcmEncodeError::Encoding(
            "incomplete PCM measurement".into(),
        ));
    }
    let mut owners = ChannelPcmSources::new(
        Arc::clone(&identity),
        &plan,
        resolved,
        profiles,
        measurement,
        request.options.joc_objects,
    )
    .map_err(PcmEncodeError::Encoding)?;
    let assets = unpack_provider_supplements().map_err(stage("spatial parameters"))?;
    let tree = assets.tree();
    let spatial_profile = EncodingProfile::selected_with_rate_and_carriage(
        request.codec_rate,
        EmdfCarriageProfile::DeployedCompat,
    );
    let providers = load_selected_main_spatial_callback_providers_for_profile(
        tree.child("ADM-F03W-APPROVED-PROVIDER-BUNDLE-V1"),
        tree.child("F01B-F03W-COLD-STATE-ASSETS-V1"),
        tree.child("METER-APPROVED-PARAMETER-ASSETS-V1"),
        tree.child("F04-RECEIVER-APPROVED-PARAMETERS-V1"),
        generate_selected_spatial_math_geometry().map_err(stage("spatial geometry"))?,
        spatial_profile,
    )
    .map_err(stage("spatial providers"))?;
    let mut renderer = FixedChannelRenderer::new(
        scene.clone(),
        spatial_profile,
        input_sha,
        SurroundHeightTrim::UNITY,
        request.options.joc_objects,
        request.joc_layout.default_emdf_signalling() == EmdfCarriageProfile::EtsiEmdf,
    )
    .map_err(stage("fixed speaker renderer"))?;
    let mut binding = plan
        .output_binding()
        .fresh_cold_execution_binding()
        .map_err(stage("F15 binding"))?;
    let mut staging =
        ProgrammeOutputStaging::from_admitted_plan(&plan).map_err(stage("PCM output staging"))?;
    let attempt = (|| {
        let mut reader = request.reader(&mut file).map_err(stage("rewinding PCM"))?;
        let mut encoded_pcm = Sha256::new();
        let mut eof = ReaderEofMachine::cold();
        let mut rows = vec![vec![0u32; 1536]; width];
        let mut carrier_delay = FixedChannelCarrierDelay::default();
        report(EncodePhase::Encoding, 0, callbacks)?;
        for index in 0..callbacks {
            check_cancelled()?;
            let callback = FrontendCallbackIndex::new(index as u32);
            let lineage =
                CallbackLineageIdentity::new(run.programme.clone(), run.attempt, callback);
            let tx = CallbackTransactionId::new(&format!("pcm-callback-{index}"))
                .map_err(stage("callback identity"))?;
            let (phase, next_reader) = if index < normal {
                let samples = reader.read_frames(1536).map_err(stage("encoding input"))?;
                let actual = if index + 1 == normal {
                    last as usize
                } else {
                    1536
                };
                if samples.len() != actual * width {
                    return Err(PcmEncodeError::Encoding(
                        "input extent changed during encoding".into(),
                    ));
                }
                digest_pcm(&mut encoded_pcm, &samples);
                for (ch, row) in rows.iter_mut().enumerate() {
                    for (cell, frame) in row.iter_mut().zip(samples.chunks_exact(width)) {
                        *cell = frame[ch].to_bits();
                    }
                    row[actual..].fill(0);
                }
                (
                    CallbackPhase::Normal,
                    Some(stage_reader_eof_fixed_pcm_callback(
                        &eof,
                        &scene,
                        callback,
                        actual as u32,
                        &rows,
                        tx,
                    )),
                )
            } else {
                if index == normal {
                    if !reader
                        .read_frames(1)
                        .map_err(stage("input EOF"))?
                        .is_empty()
                    {
                        return Err(PcmEncodeError::Encoding(
                            "input exceeds admitted PCM extent".into(),
                        ));
                    }
                    for row in &mut rows {
                        row.fill(0);
                    }
                }
                (
                    CallbackPhase::CachedDrain,
                    // The codec can retain one AU of real samples after reader EOF.
                    (eof.committed().remaining_cached_drains() != 0).then(|| {
                        stage_reader_eof_cached_drain(
                            &eof,
                            callback,
                            NormalCallbackCount::new(normal),
                            tx,
                        )
                    }),
                )
            };
            let next_reader = next_reader
                .transpose()
                .map_err(stage("reader EOF callback"))?;
            let mix = if paired {
                Some(
                    carrier_delay
                        .render(request.joc_layout, &scene, &rows)
                        .map_err(PcmEncodeError::Encoding)?,
                )
            } else {
                None
            };
            let frame = renderer
                .stage(lineage, phase, &rows, providers.spatial_audio())
                .map_err(stage("fixed spatial callback"))?;
            if frame.is_some() != (index >= 2) {
                return Err(PcmEncodeError::Encoding(
                    "spatial source clock mismatch".into(),
                ));
            }
            if let Some(frame) = frame {
                let after = if let Some(mix) = &mix {
                    let source = frame.projection().source_index();
                    let extent =
                        Flat7xD0PcmSourceExtent::for_programme_audio(source, callback, count)
                            .map_err(stage("fixed carrier source extent"))?;
                    owners
                        .encode_paired_source(
                            &plan,
                            frame.projection(),
                            frame.reader_receipt(),
                            providers.spatial_audio().qmf_receiver_functional(),
                            ChannelPairInput {
                                mix,
                                extent,
                                fft: providers.spatial_audio().qmf_mathematical_fft(),
                            },
                            |publication| match publication.route {
                                ChannelPcmOutputRoute::Single {
                                    integrity_after,
                                    pair_history: Some(history),
                                    ..
                                } => {
                                    let proposal = prepare_output_source_for_flat7x_suppressed(
                                        &binding, source,
                                    )
                                    .map_err(|e| format!("suppressed pair output: {e:?}"))?;
                                    let (output, codec) =
                                        stage_source_frame_output_with_d0_history(
                                            &mut staging,
                                            &binding,
                                            publication.codec,
                                            publication.frame,
                                            proposal,
                                            &history,
                                        )
                                        .map_err(|e| {
                                            format!("suppressed dependent history: {e:?}")
                                        })?
                                        .into_parts();
                                    Ok((output, codec, integrity_after))
                                }
                                ChannelPcmOutputRoute::Pair(pair) => {
                                    let pair = stage_published_pair(
                                        PublishedPairInput {
                                            binding: pair.binding,
                                            frame_candidate: publication.frame,
                                            metadata_source: publication.metadata,
                                            f14k_source: pair.protected,
                                            expected_source_generation_receipt: &pair.generation,
                                            d0_bsi_inputs: &pair.bsi,
                                            codec_before: publication.codec,
                                            integrity_before: pair.integrity,
                                            analysis_providers: pair.analysis,
                                            object_count: pair.object_count,
                                            surround_ex: jocforge_application::flat7x_pair_source::SurroundExMode::default(),
                                        },
                                        &mut staging,
                                        &binding,
                                        plan.source_providers(),
                                    )
                                    .map_err(|e| format!("PCM pair: {e:?}"))?;
                                    Ok((
                                        pair.output_after,
                                        pair.codec_proposal,
                                        pair.integrity_root,
                                    ))
                                }
                                ChannelPcmOutputRoute::Single { .. } => {
                                    Err("missing suppressed dependent history".into())
                                }
                            },
                        )
                        .map_err(PcmEncodeError::Encoding)?
                } else {
                    owners
                        .encode_source(
                            &plan,
                            frame.projection(),
                            frame.reader_receipt(),
                            providers.spatial_audio().qmf_receiver_functional(),
                            |metadata, candidate, codec| {
                                let proposal = prepare_pcm_output_source_from_candidate(
                                    &binding,
                                    &run.programme,
                                    &identity,
                                    metadata,
                                    candidate,
                                )
                                .map_err(|e| format!("PCM output proposal: {e:?}"))?;
                                let staged = stage_source_frame_output(
                                    &mut staging,
                                    &binding,
                                    codec,
                                    candidate,
                                    proposal,
                                )
                                .map_err(|e| format!("PCM output append: {e:?}"))?;
                                Ok(staged.into_parts())
                            },
                        )
                        .map_err(PcmEncodeError::Encoding)?
                };
                binding = binding
                    .with_after_source(after)
                    .map_err(stage("output owner"))?;
            }
            if let Some(reader_after) = next_reader {
                eof = reader_after.into_parts().0;
            }
            report(EncodePhase::Encoding, index + 1, callbacks)?;
        }
        if eof.committed().source_cursor_samples() != count
            || eof.committed().remaining_cached_drains() != 0
            || measured_pcm.finalize() != encoded_pcm.finalize()
            || hash_file(&mut file)? != input_sha
        {
            return Err(PcmEncodeError::Encoding(
                "PCM resource or sample clock changed between passes".into(),
            ));
        }
        let proposal = owners.finish(&binding).map_err(PcmEncodeError::Encoding)?;
        check_cancelled()?;
        if paired {
            let captured = capture_flat7x_experimental_candidate(&mut staging, &binding, proposal)
                .map_err(stage("paired PCM final publication"))?;
            check_cancelled()?;
            return tempfile::TempPath::try_from_path(captured.candidate_path())
                .map_err(stage("paired result path"))?
                .persist_noclobber(&absolute_output)
                .map_err(stage("paired PCM delivery"));
        }
        let finalized = finalize_output(&mut staging, &binding, proposal)
            .map_err(stage("PCM final publication"))?;
        binding
            .with_finalized(finalized)
            .map_err(stage("final output owner"))?;
        Ok(())
    })();
    if let Err(error) = attempt {
        staging.discard_pcm_attempt().map_err(|cleanup| {
            PcmEncodeError::Encoding(format!("{error}; removing partial output: {cleanup}"))
        })?;
        return Err(error);
    }
    Ok(())
}
