// pattern: Functional Core
//! Meter-domain boundaries. The selected K-matrix provider is a bounded direct slice.

mod a_weighted_loudness;
pub mod channel_meter;
pub mod dialnorm;
mod dialogue_loudness;
pub mod direct_provider_inventory;
pub mod energy_window;
pub mod installed48_renderer;
pub mod integrated_meter;
pub mod k_matrix;
pub mod lfe_delay_ring;
pub mod measurement_dependents;
pub mod measurement_receipt;
pub mod measurement_selection;
pub mod meter_prepass;
pub mod object_gain_mixer;
pub mod object_render_metadata;
pub mod object_renderer;
pub mod output_schedule;
pub mod owner;
mod physical_speech;
pub mod post_render_meter;
pub mod prepared_job_identity;
pub mod programme_measurement;
pub mod provider_set_identity;
pub mod sample_block_queue;
pub mod shared_gain_delay;
pub mod source_frame;
mod speech_score;
mod speech_spectrum;
pub mod standalone_root;
pub mod true_peak;
pub mod ungated_mean;
pub mod window_clock;
