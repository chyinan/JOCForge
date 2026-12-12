// pattern: Imperative Shell
//! Independent AC-3 audio block parser and reserved validation interfaces.
//! External tools may decode or compare only; they cannot serve production encoding.

pub mod ac3_audio_block_parser;
pub mod channel_map_validator;
pub mod eac3_parser;
pub mod frame_report;
pub mod topology_validator;
pub mod w04;
