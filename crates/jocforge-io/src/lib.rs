// pattern: Imperative Shell
//! Input readers, PCM adapters and staged output publication for the encode pipeline.

pub mod atomic_output;
pub mod bw64;
pub mod flat7x_au_append;
pub mod flat7x_batch;
pub mod flat7x_elementary_stream_stage;
pub mod pcm;
pub mod provider;
