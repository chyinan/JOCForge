// pattern: Functional Core
//! Joins a source-bound I0/D0 frame pair to F13/F14K and one role-aware F12 transition.

use jocforge_domain::{
    integrity::{
        keyless_checksum::KeylessIntegrityProvider,
        programme_owner::{
            Flat7xI0D0F12PairInput, Flat7xIntegrityPairRatePlan, IntegrityError, IntegrityIdentity,
            IntegrityProgrammeOwner,
        },
    },
    joc::emdf::metadata_owner::MetadataSourceProposal,
    timeline::{PublicationDisposition, publication_for_source},
    transaction::CallbackLineageIdentity,
};

pub use jocforge_domain::integrity::programme_owner::{
    Flat7xI0D0F12PairReceipts, IntegrityGtcFlat7xF12PairProposal,
};

use crate::{
    flat7x_pair_source::{
        Flat7xPairD0PcmFrameCandidate, Flat7xPairI0FrameCandidate, d0_identity_matches_role_map,
    },
    integrity_source_bridge::{F14kPayloadOutcome, F14kSourceCandidate},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xPairF12StageError {
    PairSourceIdentityMismatch,
    SourceExtentMismatch,
    SourceClockMismatch,
    F13ReceiptMismatch,
    F13ContainerMissing,
    F14kReceiptMismatch,
    F14kContainerMissing,
    D0ContainerCursorMissing,
    D0Block2PlacementMismatch,
    SourceGenerationReceiptMismatch,
    Integrity(IntegrityError),
}

/// Reads `len` octets starting at an arbitrary MSB-first bit offset.
fn read_bits_as_bytes(frame: &[u8], start_bit: u32, len: usize) -> Option<Vec<u8>> {
    let start = usize::try_from(start_bit).ok()?;
    let end_bit = start.checked_add(len.checked_mul(8)?)?;
    if end_bit > frame.len().checked_mul(8)? {
        return None;
    }
    let mut out = Vec::with_capacity(len);
    for byte_index in 0..len {
        let mut value = 0_u8;
        for offset in 0..8 {
            let bit = start + byte_index * 8 + offset;
            let level = (frame[bit / 8] >> (7 - (bit % 8))) & 1;
            value = (value << 1) | level;
        }
        out.push(value);
    }
    Some(out)
}

/// Inputs to one noncommitting I0/D0 F12 pair receipt stage.
pub struct Flat7xPairF12StageInput<'a> {
    pub integrity_before: &'a IntegrityProgrammeOwner,
    pub i0_frame: &'a Flat7xPairI0FrameCandidate,
    pub d0_frame: &'a Flat7xPairD0PcmFrameCandidate,
    pub f13_metadata: &'a MetadataSourceProposal,
    pub f14k_source: &'a F14kSourceCandidate,
    pub keyless_integrity: &'a KeylessIntegrityProvider,
}

/// Stages the paired F12 receipts from matching source-bound frames and their actual F13/F14K
/// proposals. I0 carries absent F13 payload evidence; D0 carries the one protected EMDF container.
#[expect(
    clippy::needless_pass_by_value,
    reason = "The typed per-source stage input is transferred as one pair transaction"
)]
pub fn stage_flat7x_pair_f12_integrity(
    input: Flat7xPairF12StageInput<'_>,
) -> Result<IntegrityGtcFlat7xF12PairProposal, Flat7xPairF12StageError> {
    let target = input.i0_frame.target();
    let i0_role_map = input.i0_frame.source_role_map_receipt();
    let d0_role_map = input.d0_frame.source_role_map_receipt();
    let d0_identity = input.d0_frame.d0_source_identity();
    if input.i0_frame.target() != target
        || i0_role_map != d0_role_map
        || i0_role_map.target() != target
        || input.i0_frame.source_identity() != i0_role_map.shared_analysis_identity()
        || !d0_identity_matches_role_map(d0_identity, d0_role_map)
    {
        return Err(Flat7xPairF12StageError::PairSourceIdentityMismatch);
    }
    if input.i0_frame.source_extent() != input.d0_frame.source_extent() {
        return Err(Flat7xPairF12StageError::SourceExtentMismatch);
    }

    let source_index = d0_identity.source_index();
    let dispatch = source_index
        .dispatch()
        .map_err(|_| Flat7xPairF12StageError::SourceClockMismatch)?;
    let au_index = match publication_for_source(source_index)
        .map_err(|_| Flat7xPairF12StageError::SourceClockMismatch)?
    {
        PublicationDisposition::Published(consumption) => consumption.au,
        PublicationDisposition::Suppressed { .. } => {
            return Err(Flat7xPairF12StageError::SourceClockMismatch);
        }
    };
    let d0_placement = input.d0_frame.block2_placement_receipt();
    let metadata_payload_sequence = input.f13_metadata.receipt().payload_sequence();
    let d0_layout = input
        .d0_frame
        .frame_candidate()
        .frame()
        .receipt()
        .frame_assembly()
        .layout();
    let authoritative_skip = d0_layout.block_two_skip_field();
    let i0_source_generation = input.i0_frame.source_generation_receipt();
    if d0_placement.au_index() != au_index
        || d0_placement.payload_sequence() != metadata_payload_sequence
        || d0_placement.block_index().zero_based_value() != 2
        || d0_placement.container_bytes() == 0
        || d0_placement.container_bytes() > 511
        || d0_placement.bit_span() != authoritative_skip.bit_span()
        || d0_placement.container_bytes() != authoritative_skip.payload_bytes()
        || d0_placement.bit_span().bit_length()
            != 10 + u32::from(d0_placement.container_bytes()) * 8
    {
        return Err(Flat7xPairF12StageError::D0Block2PlacementMismatch);
    }
    if i0_source_generation != d0_placement.source_generation_receipt()
        || input.f14k_source.source_generation_receipt() != Some(i0_source_generation)
    {
        return Err(Flat7xPairF12StageError::SourceGenerationReceiptMismatch);
    }
    let expected_lineage = CallbackLineageIdentity::new(
        d0_identity.programme_id().clone(),
        d0_identity.attempt_id(),
        d0_identity.callback_index(),
    );
    let metadata = input.f13_metadata;
    let f13 = metadata.receipt();
    if f13.programme_id() != d0_identity.programme_id()
        || f13.attempt() != d0_identity.attempt_id()
        || f13.transaction_id() != &expected_lineage
        || f13.consumer_transaction_id() != Some(d0_identity.source_transaction_id())
        || metadata.consumer_transaction_id() != Some(d0_identity.source_transaction_id())
        || f13.source_index() != source_index
        || f13.dispatch() != dispatch
        || f13.au_index() != Some(au_index)
    {
        return Err(Flat7xPairF12StageError::F13ReceiptMismatch);
    }
    let zero_slot_container = metadata
        .emdf()
        .ok_or(Flat7xPairF12StageError::F13ContainerMissing)?;
    let protected = input
        .f14k_source
        .protected_container()
        .ok_or(Flat7xPairF12StageError::F14kContainerMissing)?;
    let parsed_container = metadata
        .parsed_container()
        .ok_or(Flat7xPairF12StageError::F14kContainerMissing)?;
    let protected_length = match input.f14k_source.outcome() {
        F14kPayloadOutcome::ProtectedEmdf {
            container_bytes, ..
        } => container_bytes,
        F14kPayloadOutcome::AbsentPublishedPayloadV1 => {
            return Err(Flat7xPairF12StageError::F14kContainerMissing);
        }
    };
    if input.f14k_source.source_index() != source_index
        || input.f14k_source.dispatch() != dispatch
        || input.f14k_source.au_index() != Some(au_index)
        || input.f14k_source.payload_sequence() != Some(metadata_payload_sequence)
        || parsed_container.parsed_container().payload_sequence() != metadata_payload_sequence
        || protected_length != protected.bytes().len()
        || usize::from(d0_placement.container_bytes()) != protected_length
        || parsed_container.bytes() != protected.bytes()
        || !(1..=511).contains(&protected_length)
    {
        return Err(Flat7xPairF12StageError::F14kReceiptMismatch);
    }
    let d0_emdf_container_start = input
        .d0_frame
        .emdf_container_start()
        .ok_or(Flat7xPairF12StageError::D0ContainerCursorMissing)?;
    // A seal hook may have filled the protection slots in the published D0 frame; record
    // the slot values the frame actually carries so the integrity owner checks those.
    let d0_frame_bytes = input.d0_frame.frame_candidate().frame().frame_bytes();
    let published = read_bits_as_bytes(
        d0_frame_bytes,
        d0_emdf_container_start.bit_offset(),
        protected.bytes().len(),
    )
    .ok_or(Flat7xPairF12StageError::F14kReceiptMismatch)?;
    let sealed = protected
        .with_slots_from(&published)
        .map_err(|_| Flat7xPairF12StageError::F14kReceiptMismatch)?;
    let protected = &sealed;
    let integrity_identity = IntegrityIdentity {
        programme_id: d0_identity.programme_id().as_str().to_owned(),
        attempt: d0_identity.attempt_id().value(),
        transaction_id: d0_identity.source_transaction_id().as_str().to_owned(),
        source_index,
        dispatch,
        au_index: Some(au_index),
    };
    let callback_identity = expected_lineage;
    input
        .integrity_before
        .stage_flat7x_i0_d0_f12_pair_for_callback(
            Flat7xI0D0F12PairInput {
                identity: integrity_identity,
                rate_plan: Flat7xIntegrityPairRatePlan::from_target(target),
                i0_frame: input.i0_frame.i0_frame().frame_bytes(),
                d0_frame: input.d0_frame.frame_candidate().frame().frame_bytes(),
                d0_emdf_container_start,
                d0_zero_slot_container: zero_slot_container,
                d0_protected_container: protected,
            },
            input.keyless_integrity,
            d0_identity.programme_id(),
            d0_identity.attempt_id(),
            d0_identity.source_transaction_id(),
            &callback_identity,
        )
        .map_err(Flat7xPairF12StageError::Integrity)
}
