// pattern: Imperative Shell
//! Parses fixed-layout PCM file jobs for the native encoder.

use clap::Args;
use jocforge::{
    encode_request::{EncodeEvent, EncodePhase, FileEncodeOptions, JocObjectCount},
    pcm_encode::{
        ChannelLayout, PcmFileRequest, PcmSampleFormat, SpeakerRole, encode_pcm_file_with_events,
    },
    pcm_stream::{PcmStreamConfig, SelectedDrcProfile},
    pcm_transport::{PcmReader, StreamAdmission, write_pcm_stream, write_pcm_stream_file},
};
use jocforge_application::meter_source_bridge::{CodecRateProfile, JocReconstructionLayout};
use std::{
    error::Error,
    fs::File,
    io::{self, Read},
    path::{self, Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Args)]
#[command(
    after_help = "A nonzero WAVE speaker mask sets the slot order. Raw PCM and WAVE without a mask use the selected layout's order unless --channel-order is given. ADM XML jobs use the encode command."
)]
pub(crate) struct PcmArgs {
    /// Input WAVE or raw PCM. Use - for headerless interleaved PCM on stdin.
    #[arg(value_name = "INPUT")]
    input: PathBuf,
    /// Destination elementary EC-3 file, or - for binary stdout.
    #[arg(value_name = "OUTPUT.ec3")]
    output: PathBuf,
    /// Speaker layout for raw or unlabelled WAVE. A unique speaker mask selects it automatically.
    #[arg(long, value_name = "LAYOUT")]
    channel_layout: Option<ChannelLayout>,
    /// Physical speaker slots, e.g. FL,FR,FC,LFE,BL,BR,SL,SR for 7.1.
    #[arg(long, value_delimiter = ',', value_name = "ROLES")]
    channel_order: Option<Vec<SpeakerRole>>,
    /// Interleaved raw PCM format: s16le, s24le, s32le or f32le. Omit for WAVE.
    #[arg(long, requires_all = ["sample_rate", "channel_layout"], value_name = "FORMAT")]
    input_format: Option<PcmSampleFormat>,
    /// Sample rate in Hz for raw PCM.
    #[arg(long, requires = "input_format", value_parser = clap::value_parser!(u32).range(48_000..=48_000))]
    sample_rate: Option<u32>,
    /// Output JOC reconstruction layout.
    #[arg(long, value_name = "LAYOUT", value_parser = crate::command::joc_layout_parser(), default_value = "idx3")]
    joc_layout: JocReconstructionLayout,
    /// Number of coded JOC objects. Reduced counts require an offline file with enough object slots.
    #[arg(long, value_parser = crate::command::object_count_parser(), default_value = "15")]
    joc_objects: JocObjectCount,
    /// Carrier bitrate in kbps, or D0 bitrate for a paired output.
    #[arg(long, value_name = "KBPS", value_parser = crate::command::carrier_rate_parser())]
    data_rate: Option<String>,
    /// Aggregate bitrate for paired output (idx1, idx2 or idx4).
    #[arg(long, value_name = "KBPS", conflicts_with = "data_rate", value_parser = crate::command::total_rate_parser(false))]
    total_rate: Option<String>,
    /// Dynamic range profile for line-mode playback.
    #[arg(long, value_name = "PROFILE", value_parser = ["none", "film_light", "film_standard", "music_light", "music_standard"], default_value = "film_light")]
    line_mode_drc_profile: String,
    /// Dynamic range profile for RF-mode playback.
    #[arg(long, value_name = "PROFILE", value_parser = ["none", "film_light", "film_standard", "music_light", "music_standard"], default_value = "film_light")]
    rf_mode_drc_profile: String,
    /// Set dialnorm in dB (-31 to -1) and use one-pass encoding. Pipes default to -31.
    #[arg(long, value_name = "DB", allow_hyphen_values = true, value_parser = clap::value_parser!(i8).range(-31..=-1))]
    custom_dialnorm: Option<i8>,
    /// Opt in to experimental Flat7x (idx1) for a one-pass stream.
    #[arg(long)]
    experimental_flat7x: bool,
}

impl PcmArgs {
    pub(crate) fn encode(self) -> Result<(), Box<dyn Error>> {
        if self.experimental_flat7x && self.joc_layout != JocReconstructionLayout::Flat7x {
            return Err("--experimental-flat7x requires --joc-layout idx1 or flat7x".into());
        }
        let codec_rate = if let Some(total) = &self.total_rate {
            if !self.joc_layout.uses_seven_carriers() {
                return Err(
                    "--total-rate requires a paired JOC layout (idx1, idx2 or idx4)".into(),
                );
            }
            crate::command::paired_codec_rate(total)
        } else {
            CodecRateProfile::from_xml_token(self.data_rate.as_deref().unwrap_or("1024"))
        }
        .expect("clap validates the bitrate");
        if let Some(dialnorm) = self.custom_dialnorm {
            return self.encode_stream(codec_rate, dialnorm);
        }
        if self.input == Path::new("-") || self.output == Path::new("-") {
            return self.encode_stream(codec_rate, -31);
        }
        if self.experimental_flat7x {
            return Err(
                "use --custom-dialnorm or a pipe for the experimental Flat7x stream".into(),
            );
        }
        let request = PcmFileRequest {
            input: path::absolute(self.input)?,
            output: path::absolute(self.output)?,
            channel_layout: self.channel_layout,
            channel_order: self.channel_order,
            input_format: self.input_format,
            sample_rate: self.sample_rate,
            joc_layout: self.joc_layout,
            codec_rate,
            options: FileEncodeOptions {
                joc_objects: self.joc_objects,
                line_mode_drc_profile: self.line_mode_drc_profile,
                rf_mode_drc_profile: self.rf_mode_drc_profile,
                dialogue_intelligence: false,
                ..FileEncodeOptions::default()
            },
        };
        encode_pcm_file_with_events(&request, Some(&report_progress), &AtomicBool::new(false))?;
        Ok(())
    }

    fn encode_stream(&self, rate: CodecRateProfile, dialnorm: i8) -> Result<(), Box<dyn Error>> {
        if self.joc_objects != JocObjectCount::Fifteen {
            return Err("one-pass PCM currently requires --joc-objects 15".into());
        }
        if let Some(format) = self.input_format {
            let layout = self.channel_layout.expect("raw PCM requires a layout");
            let input: Box<dyn Read> = if self.input == Path::new("-") {
                Box::new(io::stdin().lock())
            } else {
                Box::new(File::open(&self.input)?)
            };
            let reader = PcmReader::raw(
                input,
                format,
                self.sample_rate.expect("raw PCM requires a rate"),
                layout,
                self.channel_order
                    .as_deref()
                    .unwrap_or_else(|| layout.speakers()),
            )?;
            self.write_stream(reader, rate, dialnorm)
        } else {
            if self.input == Path::new("-") {
                return Err(
                    "raw PCM on stdin requires --input-format, --sample-rate and --channel-layout"
                        .into(),
                );
            }
            let reader = PcmReader::wave_with_layout(
                File::open(&self.input)?,
                self.channel_layout,
                self.channel_order.as_deref(),
            )?;
            self.write_stream(reader, rate, dialnorm)
        }
    }

    fn write_stream(
        &self,
        reader: PcmReader<impl Read>,
        rate: CodecRateProfile,
        dialnorm: i8,
    ) -> Result<(), Box<dyn Error>> {
        let scene = reader.scene();
        let config = PcmStreamConfig {
            channel_layout: scene.layout(),
            channel_order: Some(scene.order().to_vec()),
            sample_rate: 48_000,
            joc_layout: self.joc_layout,
            codec_rate: rate,
            dialnorm,
            line_drc: SelectedDrcProfile::from_xml_value(&self.line_mode_drc_profile)
                .expect("clap validates line DRC"),
            rf_drc: SelectedDrcProfile::from_xml_value(&self.rf_mode_drc_profile)
                .expect("clap validates RF DRC"),
        };
        let admission = if self.experimental_flat7x {
            StreamAdmission::ExperimentalFlat7x
        } else {
            StreamAdmission::Standard
        };
        if self.output == Path::new("-") {
            write_pcm_stream(reader, &mut io::stdout().lock(), config, admission)?;
        } else {
            write_pcm_stream_file(reader, &path::absolute(&self.output)?, config, admission)?;
        }
        Ok(())
    }
}

fn report_progress(event: EncodeEvent) {
    if let EncodeEvent::Progress(phase, done, total) = event {
        if done == total || done % (total / 10).max(1) == 0 {
            let label = match phase {
                EncodePhase::Metering => "Metering",
                EncodePhase::Encoding => "Encoding",
            };
            eprintln!("{label} {done}/{total}");
        }
    }
}
