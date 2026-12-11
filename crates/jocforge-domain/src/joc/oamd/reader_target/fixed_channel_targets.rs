// pattern: Functional Core
//! Binds the fixed speaker scene and its two PCM windows to the target reader.

use crate::{
    frontend::channel_scene::{ChannelRoute, ChannelScene},
    source_axis::{SourceAxisBinding, SourceAxisOwnerGeneration},
    spatial::bed_source_points::selected_bed_source_points,
    timeline::CodecSourceIndex,
    transaction::CallbackLineageIdentity,
};

use super::{
    ReaderSources, ReaderTargetCallbackInputs, ReaderTargetError, ReaderTargetPass,
    ReaderTargetStageProposal, ReaderTargetState, SAMPLES_PER_ENERGY_ROW, SELECTED_PROFILE_ID,
    TARGET_ROWS, stage_reader_target_with_sources,
};

/// The input windows contain the direct LFE followed by 15 P15 targets.
/// Each target's physical source contributes at unity to its own row.
pub(crate) fn stage_fixed_channel_targets(
    state: &ReaderTargetState,
    scene: &ChannelScene,
    lineage: &CallbackLineageIdentity,
    input_sha256: [u8; 32],
    previous: &[f32],
    current: &[f32],
) -> Result<ReaderTargetStageProposal, ReaderTargetError> {
    let previous_overlap_rows = regular_pcm_rows(previous)?;
    let current_mixer_rows = regular_pcm_rows(current)?;
    let mut xyz_words = [0; TARGET_ROWS * 3];
    let mut ids = [u32::MAX; TARGET_ROWS];
    let mut attributes = [0; TARGET_ROWS];
    let mut assignment = [0; TARGET_ROWS];
    let mut target_sources = [None; TARGET_ROWS];
    let beds = selected_bed_source_points();
    let mut source_count = 0usize;
    let slots = scene
        .coded_target_slots(state.object_count)
        .map_err(|_| ReaderTargetError::ProfileUnsupported)?;
    for (channel, target) in scene.channels().iter().zip(slots) {
        let (id, xyz, attribute) = match channel.route() {
            ChannelRoute::DirectLfe => continue,
            ChannelRoute::Bed { role_id, xyz } => {
                let bed = beds
                    .iter()
                    .find(|bed| bed.bed_id() == role_id)
                    .ok_or(ReaderTargetError::InputError)?;
                (role_id, xyz, bed.packed_attribute())
            }
            ChannelRoute::StaticObject { object_id, xyz } => (object_id, xyz, 0),
        };
        let target = target.ok_or(ReaderTargetError::InputError)?;
        xyz_words[target * 3..target * 3 + 3].copy_from_slice(&xyz.map(f32::to_bits));
        ids[target] = u32::from(id);
        attributes[target] = attribute;
        assignment[target] = 1;
        target_sources[target] = Some(source_count);
        source_count += 1;
    }

    // A stable target order makes the delivered controls independent of the
    // order of physical PCM lanes. Matrix columns follow the input declaration.
    let mut active_targets = Vec::with_capacity(source_count);
    let mut matrix = vec![0.0; source_count * source_count];
    for (target, source) in target_sources.into_iter().enumerate() {
        if let Some(source) = source {
            matrix[active_targets.len() * source_count + source] = 1.0;
            active_targets.push(target as u8);
        }
    }
    let callback = lineage.callback_index();
    let axis = SourceAxisBinding::new(
        (0..source_count as u64)
            .map(CodecSourceIndex::new)
            .collect::<Vec<_>>(),
        SourceAxisOwnerGeneration::new(u64::from(callback.value())),
        input_sha256,
        lineage.clone(),
        callback,
    )
    .map_err(|_| ReaderTargetError::SourceAxisMismatch)?;
    let input = ReaderTargetCallbackInputs {
        callback_index: callback,
        reader_enabled: callback.value() >= 2,
        programme_id: lineage.programme_id().clone(),
        attempt_id: lineage.attempt_id(),
        transaction_id: lineage.clone(),
        source_axis: &axis,
        source_flags_axis: &axis,
        profile_id: SELECTED_PROFILE_ID,
        current_xyz_words: &xyz_words,
        current_ids: &ids,
        current_attributes: &attributes,
        assignment_active: &assignment,
        active_target_indices: &active_targets,
        matrix: &matrix,
        source_flags: &[0; TARGET_ROWS][..source_count],
        previous_overlap_rows,
        current_mixer_rows,
    };
    stage_reader_target_with_sources(
        state,
        &input,
        ReaderTargetPass::Main,
        ReaderSources::FixedChannels(scene),
    )
}

fn regular_pcm_rows(window: &[f32]) -> Result<[&[f32]; TARGET_ROWS], ReaderTargetError> {
    if window.len() != (TARGET_ROWS + 1) * SAMPLES_PER_ENERGY_ROW {
        return Err(ReaderTargetError::InputError);
    }
    Ok(std::array::from_fn(|target| {
        let first = (1 + target) * SAMPLES_PER_ENERGY_ROW;
        &window[first..first + SAMPLES_PER_ENERGY_ROW]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frontend::channel_scene::ChannelLayout,
        timeline::FrontendCallbackIndex,
        transaction::{AttemptId, ProgrammeId},
    };

    fn lineage(generation: u32) -> CallbackLineageIdentity {
        CallbackLineageIdentity::new(
            ProgrammeId::new("fixed-channel-reader-test").unwrap(),
            AttemptId::new(9),
            FrontendCallbackIndex::new(generation),
        )
    }

    #[test]
    fn real_scene_roles_reach_control_history_and_wire_in_stable_target_order() {
        let mut samples = vec![0.0; (TARGET_ROWS + 1) * SAMPLES_PER_ENERGY_ROW];
        for row in 0..=TARGET_ROWS {
            samples[row * SAMPLES_PER_ENERGY_ROW + row] = 0.5;
        }
        for layout in ChannelLayout::ALL {
            let canonical = ChannelScene::new(layout, layout.speakers()).unwrap();
            let reversed_order: Vec<_> = layout.speakers().iter().rev().copied().collect();
            let reversed = ChannelScene::new(layout, &reversed_order).unwrap();
            let mut state = ReaderTargetState::cold();
            let mut reversed_state = ReaderTargetState::cold();
            for generation in 0..4 {
                let lineage = lineage(generation);
                let canonical_update = stage_fixed_channel_targets(
                    &state, &canonical, &lineage, [1; 32], &samples, &samples,
                )
                .unwrap();
                let other = stage_fixed_channel_targets(
                    &reversed_state,
                    &reversed,
                    &lineage,
                    [2; 32],
                    &samples,
                    &samples,
                )
                .unwrap();
                assert_eq!(canonical_update.next_state(), other.next_state());
                let active = canonical_update.delivered_controls.active_target_slots();
                assert_eq!(active.len() + 1, canonical.channels().len());
                for channel in canonical.channels() {
                    if let Some(target) = channel.speaker().target_slot() {
                        assert!(
                            active
                                .iter()
                                .any(|slot| usize::from(slot.value()) == target)
                        );
                        let (id, xyz) = match channel.route() {
                            ChannelRoute::Bed { role_id, xyz } => (role_id, xyz),
                            ChannelRoute::StaticObject { object_id, xyz } => (object_id, xyz),
                            ChannelRoute::DirectLfe => unreachable!(),
                        };
                        assert_eq!(
                            canonical_update.next_state().current_ids[target],
                            u32::from(id)
                        );
                        assert_eq!(
                            canonical_update.next_state().current_xyz_words
                                [target * 3..target * 3 + 3],
                            xyz.map(f32::to_bits)
                        );
                    }
                }
                if generation >= 2 {
                    let receipt = canonical_update.pending_receipt().unwrap();
                    let reversed_receipt = other.pending_receipt().unwrap();
                    assert_eq!(receipt.id11_body(), reversed_receipt.id11_body());
                    assert_ne!(receipt.id11_body().len(), 0);
                    assert_eq!(receipt.target_words(), reversed_receipt.target_words());
                    assert_eq!(
                        receipt.target_words()[..6],
                        [0, 0, 0, 1.0f32.to_bits(), 0, 0]
                    );
                } else {
                    assert!(canonical_update.pending_receipt().is_none());
                }
                (state, _) = canonical_update.into_parts_for_test();
                (reversed_state, _) = other.into_parts_for_test();
            }
        }
    }

    #[test]
    fn the_reader_checks_window_shape_generation_and_regular_pcm() {
        let layout = ChannelLayout::FiveOne;
        let scene = ChannelScene::new(layout, layout.speakers()).unwrap();
        let state = ReaderTargetState::cold();
        let mut samples = vec![0.0; (TARGET_ROWS + 1) * SAMPLES_PER_ENERGY_ROW];
        assert!(matches!(
            stage_fixed_channel_targets(
                &state,
                &scene,
                &lineage(0),
                [0; 32],
                &samples[..2],
                &samples
            ),
            Err(ReaderTargetError::InputError)
        ));
        assert!(matches!(
            stage_fixed_channel_targets(&state, &scene, &lineage(1), [0; 32], &samples, &samples),
            Err(ReaderTargetError::CallbackOrder)
        ));
        samples[SAMPLES_PER_ENERGY_ROW] = f32::NAN;
        assert!(matches!(
            stage_fixed_channel_targets(&state, &scene, &lineage(0), [0; 32], &samples, &samples),
            Err(ReaderTargetError::InputError)
        ));
    }
}
