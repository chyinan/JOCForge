// pattern: Imperative Shell
//! Two-pass file encoding of a declared fixed speaker layout.

use std::{
    fmt,
    fs::File,
    io::{self, Seek},
    path::PathBuf,
    sync::Arc,
};

use crate::{
    channel_meter::fixed_layout_meter,
    encode_request::{FileEncodeOptions, JocObjectCount, fresh_run_identity},
    meter_prepass::unpack_provider_supplements,
    output_publication::{ProgrammeOutputStaging, finalize_output, stage_source_frame_output},
    selected_spatial_callback_providers::load_selected_main_spatial_callback_providers_for_profile,
};
pub use jocforge_application::channel_pcm_source::{ChannelLayout, SpeakerRole};
use jocforge_application::{
    channel_pcm_source::{
        AdmSampleCount, CallbackPhase, ChannelPcmSources, FixedChannelRenderer,
        PreparedInputResourceIdentity, PreparedPcmProvenance, SelectedDrcProfile,
        SurroundHeightTrim, programme_counts,
    },
    drc_source_bridge::CallbackLineageIdentity,
    independent_meter_callback::{CallbackTransactionId, generate_selected_spatial_math_geometry},
    meter_finalization_bridge::PreparedJobInputIdentity,
    meter_source_bridge::{
        CodecRateProfile, EmdfCarriageProfile, EncodingProfile, JocReconstructionLayout,
        resolve_selected_profile,
    },
    output_publication::{admit_pcm_f15_plan, prepare_pcm_output_source_from_candidate},
    reader_eof_callback::{
        ReaderEofMachine, stage_reader_eof_cached_drain, stage_reader_eof_fixed_pcm_callback,
    },
};
pub use jocforge_io::pcm::fixed_layout::PcmSampleFormat;
use jocforge_io::pcm::{
    fixed_layout::{PcmReader, pcm_resource_sha256},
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
pub struct PcmEncodeError(String);

impl fmt::Display for PcmEncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PcmEncodeError {}

fn stage<T: fmt::Debug>(name: &'static str) -> impl FnOnce(T) -> PcmEncodeError {
    move |error| PcmEncodeError(format!("{name}: {error:?}"))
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
            || options.joc_objects != JocObjectCount::Fifteen
            || options.height_trim_5_1 != defaults.height_trim_5_1
            || options.surround_trim_5_1 != defaults.surround_trim_5_1
            || options.metering_mode != "1770-4"
            || options.dialogue_intelligence
            || options.custom_dialnorm.is_some()
            || options.speech_threshold != defaults.speech_threshold
            || options.preferred_downmix_mode != defaults.preferred_downmix_mode
            || options.loro_center_mix_level != defaults.loro_center_mix_level
            || options.loro_surround_mix_level != defaults.loro_surround_mix_level
            || options.ltrt_center_mix_level != defaults.ltrt_center_mix_level
            || options.ltrt_surround_mix_level != defaults.ltrt_surround_mix_level
        {
            return Err(PcmEncodeError(
                "unsupported fixed PCM metadata or render options".into(),
            ));
        }
        let parse = |name: &str| {
            SelectedDrcProfile::from_xml_value(name)
                .filter(|profile| *profile != SelectedDrcProfile::Speech)
                .ok_or_else(|| PcmEncodeError(format!("unsupported fixed PCM DRC profile {name}")))
        };
        Ok([
            parse(&options.line_mode_drc_profile)?,
            parse(&options.rf_mode_drc_profile)?,
        ])
    }
}

/// Measures a seekable source, encodes it through the JOC owners and publishes at verified EOF.
pub fn encode_pcm_file(request: &PcmFileRequest) -> Result<(), PcmEncodeError> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("jocforge-fixed-pcm".into())
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || encode_file(request))
            .map_err(stage("PCM worker"))?
            .join()
            .map_err(|_| PcmEncodeError("PCM worker panicked".into()))?
    })
}

fn digest_pcm(digest: &mut Sha256, samples: &[f32]) {
    for sample in samples {
        digest.update(sample.to_le_bytes());
    }
}

fn encode_file(request: &PcmFileRequest) -> Result<(), PcmEncodeError> {
    let profiles = request.drc_profiles()?;
    if !request.joc_layout.uses_five_carriers() {
        return Err(PcmEncodeError(
            "paired fixed PCM output requires a seven-carrier source transaction".into(),
        ));
    }
    if request
        .output
        .try_exists()
        .map_err(stage("output metadata"))?
    {
        return Err(PcmEncodeError("output already exists".into()));
    }
    let dimensions = EncodingProfile::selected_with_rate_and_carriage_and_joc_reconstruction_layout(
        request.codec_rate,
        EmdfCarriageProfile::DeployedCompat,
        request.joc_layout,
    );
    let resolved = resolve_selected_profile(&dimensions).map_err(stage("output profile"))?;
    let mut file = File::open(&request.input).map_err(stage("opening PCM input"))?;
    let resource_bytes = file.metadata().map_err(stage("PCM source length"))?.len();
    let input_sha = pcm_resource_sha256(&mut file).map_err(stage("PCM source identity"))?;
    let mut reader = request.reader(&mut file).map_err(stage("PCM format"))?;
    let scene = reader.scene().clone();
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
        PreparedJobInputIdentity::for_pcm(
            PreparedInputResourceIdentity::new(input_sha, resource_bytes),
            provenance,
            profiles[0],
            profiles[1],
        )
        .map_err(stage("PCM input admission"))?,
    );
    let (normal, _, callbacks, _, _, last) =
        programme_counts(AdmSampleCount::new(count).map_err(stage("source clock"))?)
            .map_err(stage("programme clock"))?
            .as_tuple();
    u32::try_from(callbacks).map_err(stage("callback clock extent"))?;
    let run = fresh_run_identity().map_err(stage("PCM attempt"))?;
    let absolute_output = std::path::absolute(&request.output).map_err(stage("PCM output path"))?;
    let destination = absolute_output
        .to_str()
        .ok_or_else(|| PcmEncodeError("UTF-8 output path required".into()))?;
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
        .map_err(PcmEncodeError)?;
    let mut measured_pcm = Sha256::new();
    loop {
        let data = reader.read_frames(1536).map_err(stage("meter input"))?;
        if data.is_empty() {
            break;
        }
        digest_pcm(&mut measured_pcm, &data);
        meter
            .push_interleaved(&data)
            .map_err(stage("PCM measurement"))?;
    }
    let (meter_reference, measurement) = meter.finish().map_err(stage("meter EOF"))?.into_parts();
    if meter_reference.generation().value() != normal + measurement.receipt().zero_drains()
        || meter_reference.state_sha256() != measurement.receipt().meter_terminal_sha256()
    {
        return Err(PcmEncodeError("incomplete PCM measurement".into()));
    }
    let mut owners = ChannelPcmSources::new(
        Arc::clone(&identity),
        &plan,
        resolved,
        profiles,
        measurement,
        request.options.joc_objects,
    )
    .map_err(PcmEncodeError)?;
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
        false,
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
        for index in 0..callbacks {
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
                    return Err(PcmEncodeError(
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
                    stage_reader_eof_fixed_pcm_callback(
                        &eof,
                        &scene,
                        callback,
                        actual as u32,
                        &rows,
                        tx,
                    ),
                )
            } else {
                if index == normal {
                    if !reader
                        .read_frames(1)
                        .map_err(stage("input EOF"))?
                        .is_empty()
                    {
                        return Err(PcmEncodeError("input exceeds admitted PCM extent".into()));
                    }
                    for row in &mut rows {
                        row.fill(0);
                    }
                }
                (
                    CallbackPhase::CachedDrain,
                    stage_reader_eof_cached_drain(
                        &eof,
                        callback,
                        NormalCallbackCount::new(normal),
                        tx,
                    ),
                )
            };
            let next_reader = next_reader.map_err(stage("reader EOF callback"))?;
            let frame = renderer
                .stage(lineage, phase, &rows, providers.spatial_audio())
                .map_err(stage("fixed spatial callback"))?;
            if frame.is_some() != (index >= 2) {
                return Err(PcmEncodeError("spatial source clock mismatch".into()));
            }
            if let Some(frame) = frame {
                let after = owners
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
                    .map_err(PcmEncodeError)?;
                binding = binding
                    .with_after_source(after)
                    .map_err(stage("output owner"))?;
            }
            eof = next_reader.into_parts().0;
        }
        if eof.committed().source_cursor_samples() != count
            || eof.committed().remaining_cached_drains() != 0
            || measured_pcm.finalize() != encoded_pcm.finalize()
            || pcm_resource_sha256(&mut file).map_err(stage("final source identity"))? != input_sha
        {
            return Err(PcmEncodeError(
                "PCM resource or sample clock changed between passes".into(),
            ));
        }
        let proposal = owners.finish(&binding).map_err(PcmEncodeError)?;
        let finalized = finalize_output(&mut staging, &binding, proposal)
            .map_err(stage("PCM final publication"))?;
        binding
            .with_finalized(finalized)
            .map_err(stage("final output owner"))?;
        Ok(())
    })();
    if attempt.is_err() {
        staging.abandon_attempt();
    }
    attempt
}
