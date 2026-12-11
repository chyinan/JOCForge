// pattern: Functional Core
//! Domain boundaries only. Algorithms require an approved specification.

pub mod analysis;
pub mod codec;
pub mod drc;
mod dsp_workers;
pub use dsp_workers::join_dsp_tasks;
pub mod frontend;
pub mod integrity;
pub mod joc;
pub mod meter;
pub mod numeric;
pub mod profile;
pub mod programme_metadata;
pub mod publication;
pub mod source_axis;
pub mod spatial;
pub mod state;
pub mod timeline;
pub mod transaction;
pub mod transform;
