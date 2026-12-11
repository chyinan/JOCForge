// pattern: Functional Core
//! Aligns the two independent and dependent carrier transforms with the active spatial callback.

use jocforge_application::{
    channel_pcm_source::ChannelScene, meter_source_bridge::JocReconstructionLayout,
    source_frame_bridge::Flat7xSceneMix,
};
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct FixedChannelCarrierDelay {
    queued: VecDeque<Flat7xSceneMix>,
}

impl FixedChannelCarrierDelay {
    pub(crate) fn render(
        &mut self,
        layout: JocReconstructionLayout,
        scene: &ChannelScene,
        rows: &[Vec<u32>],
    ) -> Result<Flat7xSceneMix, String> {
        let mix = Flat7xSceneMix::render_fixed_channels(layout, scene, rows)
            .map_err(|error| format!("fixed carrier mix: {error:?}"))?;
        // The reader/receiver and codec each have two priming callbacks before published AU zero.
        if self.queued.is_empty() {
            self.queued.resize(4, mix.silence());
        }
        self.queued.push_back(mix);
        let mut current = self
            .queued
            .pop_front()
            .expect("the current carrier window was just queued");
        current.align_analysis_windows(&self.queued[0], &self.queued[1]);
        Ok(current)
    }
}
