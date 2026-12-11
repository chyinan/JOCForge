// pattern: Imperative Shell
//! Process entry for the selected-profile encode pipeline.
//!
//! The encode pipeline itself lives in the `jocforge-pipeline` library. This crate owns argument
//! parsing, process exit codes and the binary entry only; it re-exports the pipeline modules under
//! the names the CLI and its integration tests already use.
//!
//! Direct `jocforge-domain` callers handle `Option` from
//! `PreparedJobInputIdentity::graph_provenance()` and
//! `NormalizedJobConfigurationIdentity::job_xml_sha256()` for sources with or without ADM
//! provenance. The ADM-specific `jocforge_application::PreparedJobInput::job_xml_sha256()`
//! returns `[u8; 32]`.

#[cfg(not(target_arch = "wasm32"))]
pub use jocforge_pipeline::{pcm_encode, pcm_stream, pcm_transport};

pub use jocforge_pipeline::{
    encode_request, independent_meter_callback, meter_callback_stage, meter_prepass,
    meter_source_bridge, output_publication, selected_meter_provider_identity,
    selected_spatial_callback_providers, source_execution,
};
