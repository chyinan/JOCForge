// pattern: Functional Core
//! One-time fanout capability for the selected installed48 post-window payload.

use super::spatial_control::{
    SpatialControlMachine, SpatialControlRenderAuthority, SpatialControlRenderIdentity,
};
use super::{SpatialControlDigest, SpatialControlJoinMetadata, SpatialControlProviderLineage};
use crate::{
    numeric::{FiniteF32, FiniteF32Error},
    profile::EncodingProfile,
    source_axis::{SelectedSourceRowDimensions, SelectedSourceRowShapeError, SourceAxisBinding},
    spatial::source_flags::{SourceFlagsAttempt, SourceFlagsProgrammeId},
    timeline::CodecSourceIndex,
    timeline::FrontendCallbackIndex,
    transaction::CallbackLineageIdentity,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const SOURCE_COUNT: usize = 48;
const SAMPLES_PER_SOURCE: usize = 3072;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallbackPhase {
    Normal,
    CachedDrain,
    FreshZeroInputDrain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostWindowBoundary {
    Installed48PostWindow48x3072,
    ActiveSourceAxisPostWindow3072,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioPayloadSha256([u8; 32]);

/// Opaque identity allocated once for a single spatial-control render stage.
#[derive(Debug)]
pub struct RenderStageIdentity;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostWindowFanoutError {
    PayloadShape,
    NonFinitePayload,
    CallbackIdentityMismatch,
    SourceAxisCapacityExceeded,
}

#[derive(Clone)]
struct PostWindowLineage {
    programme_id: Arc<SourceFlagsProgrammeId>,
    attempt: SourceFlagsAttempt,
    phase: CallbackPhase,
    boundary: PostWindowBoundary,
    payload_sha256: AudioPayloadSha256,
    payload_byte_count: u64,
    source_axis: Arc<SourceAxisBinding>,
    render_stage_identity: Arc<RenderStageIdentity>,
    render_identity: Arc<SpatialControlRenderIdentity>,
    spatial_control_after_proposal_identity: Option<Arc<SpatialControlJoinMetadata>>,
}

/// A single-use proposal owned by the future spatial-control renderer.
///
/// Its renderer-only constructor has no public raw-input counterpart. The consumed proposal
/// yields exactly one view for each selected consumer.
///
/// ```compile_fail
/// use jocforge_domain::spatial::post_window_fanout::CurrentFeaturesAudioView;
/// fn requires_clone<T: Clone>() {}
/// requires_clone::<CurrentFeaturesAudioView>();
/// ```
/// ```compile_fail
/// use jocforge_domain::spatial::post_window_fanout::SpatialAudioPostWindowView;
/// fn requires_copy<T: Copy>() {}
/// requires_copy::<SpatialAudioPostWindowView>();
/// ```
/// ```compile_fail
/// use jocforge_domain::spatial::post_window_fanout::{
///     CurrentFeaturesAudioView, SpatialAudioPostWindowView,
/// };
/// fn current_features_only(_: CurrentFeaturesAudioView) {}
/// fn cannot_substitute_spatial_view(view: SpatialAudioPostWindowView) {
///     current_features_only(view);
/// }
/// ```
/// ```compile_fail
/// use jocforge_domain::spatial::post_window_fanout::PostWindowRenderProposal;
/// fn consume_twice(proposal: PostWindowRenderProposal) {
///     let _ = proposal.fanout();
///     let _ = proposal.fanout();
/// }
/// ```
/// ```compile_fail
/// use jocforge_domain::spatial::spatial_control::SpatialControlRenderAuthority;
/// let _authority = SpatialControlRenderAuthority::from_spatial_control_renderer();
/// ```
#[must_use]
pub struct PostWindowRenderProposal {
    payload: Arc<Vec<FiniteF32>>,
    lineage: PostWindowLineage,
}

/// Linear read-only audio view for CurrentFeatures.
#[must_use]
pub struct CurrentFeaturesAudioView {
    payload: Arc<Vec<FiniteF32>>,
    lineage: PostWindowLineage,
}

/// Linear read-only audio view reserved for the future spatial-audio input assembler.
#[allow(dead_code)]
#[must_use]
pub struct SpatialAudioPostWindowView {
    payload: Arc<Vec<FiniteF32>>,
    lineage: PostWindowLineage,
}

/// The renderer already owns source-major rows. Borrow them through validation
/// and hashing so the fanout does not need an intermediate flattened buffer.
pub(super) enum PostWindowSamples<'a> {
    Flat(Vec<f32>),
    Rows(&'a [Vec<u32>]),
}

impl PostWindowSamples<'_> {
    fn pack(
        self,
        expected: usize,
    ) -> Result<(Arc<Vec<FiniteF32>>, AudioPayloadSha256), PostWindowFanoutError> {
        let mut hasher = Sha256::new();
        let mut samples = Vec::with_capacity(expected);
        // Hash contiguous blocks in source order. The final block may be short.
        let mut bytes = [0; 4096];
        let mut push = |values: &[u32]| -> Result<(), PostWindowFanoutError> {
            for chunk in values.chunks(1024) {
                for (dst, &bits) in bytes.chunks_exact_mut(4).zip(chunk) {
                    samples.push(FiniteF32::new(f32::from_bits(bits)).map_err(map_finite_error)?);
                    dst.copy_from_slice(&bits.to_le_bytes());
                }
                hasher.update(&bytes[..chunk.len() * 4]);
            }
            Ok(())
        };
        match self {
            Self::Flat(values) => {
                if values.len() != expected {
                    return Err(PostWindowFanoutError::PayloadShape);
                }
                for chunk in values.chunks(1024) {
                    for (dst, &value) in bytes.chunks_exact_mut(4).zip(chunk) {
                        samples.push(FiniteF32::new(value).map_err(map_finite_error)?);
                        dst.copy_from_slice(&value.to_le_bytes());
                    }
                    hasher.update(&bytes[..chunk.len() * 4]);
                }
            }
            Self::Rows(rows) => {
                if rows.len() != expected / SAMPLES_PER_SOURCE
                    || rows.iter().any(|row| row.len() != SAMPLES_PER_SOURCE)
                {
                    return Err(PostWindowFanoutError::PayloadShape);
                }
                for row in rows {
                    push(row)?;
                }
            }
        }
        Ok((
            Arc::new(samples),
            AudioPayloadSha256(hasher.finalize().into()),
        ))
    }
}

impl PostWindowRenderProposal {
    /// Future spatial-control renderer entry. The producer supplies one complete source-major view.
    #[allow(dead_code)]
    pub(super) fn try_from_spatial_control_renderer(
        _authority: SpatialControlRenderAuthority,
        programme_id: SourceFlagsProgrammeId,
        attempt: SourceFlagsAttempt,
        spatial_control_after_proposal_identity: Arc<SpatialControlJoinMetadata>,
        phase: CallbackPhase,
        source_axis: Arc<SourceAxisBinding>,
        payload: Vec<f32>,
    ) -> Result<Self, PostWindowFanoutError> {
        let render_identity = Arc::new(spatial_control_after_proposal_identity.render_identity());
        Self::from_render_identity(
            programme_id,
            attempt,
            render_identity,
            Some(spatial_control_after_proposal_identity),
            phase,
            source_axis,
            PostWindowSamples::Flat(payload),
        )
    }

    /// Selected callback path: bind before-state identity now; the parent after-state join is
    /// produced only after later callback stages have completed.
    pub(super) fn try_from_spatial_control_callback(
        _authority: SpatialControlRenderAuthority,
        owner: &SpatialControlMachine,
        transaction_id: CallbackLineageIdentity,
        phase: CallbackPhase,
        source_axis: Arc<SourceAxisBinding>,
        payload: PostWindowSamples<'_>,
    ) -> Result<Self, PostWindowFanoutError> {
        let render_identity = Arc::new(
            owner
                .render_identity(transaction_id)
                .map_err(|_| PostWindowFanoutError::CallbackIdentityMismatch)?,
        );
        let programme_id = render_identity.transaction_id().programme_id().clone();
        let attempt = render_identity.transaction_id().attempt_id();
        Self::from_render_identity(
            programme_id,
            attempt,
            render_identity,
            None,
            phase,
            source_axis,
            payload,
        )
    }

    fn from_render_identity(
        programme_id: SourceFlagsProgrammeId,
        attempt: SourceFlagsAttempt,
        render_identity: Arc<SpatialControlRenderIdentity>,
        spatial_control_after_proposal_identity: Option<Arc<SpatialControlJoinMetadata>>,
        phase: CallbackPhase,
        source_axis: Arc<SourceAxisBinding>,
        payload: PostWindowSamples<'_>,
    ) -> Result<Self, PostWindowFanoutError> {
        let source_count = u16::try_from(source_axis.source_count())
            .map_err(|_| PostWindowFanoutError::PayloadShape)?;
        match SelectedSourceRowDimensions::for_active_source_count(source_count) {
            Ok(_) => {}
            Err(SelectedSourceRowShapeError::SourceAxisCapacityExceeded { .. }) => {
                return Err(PostWindowFanoutError::SourceAxisCapacityExceeded);
            }
            Err(SelectedSourceRowShapeError::PhysicalRowCountOutsideSelectedProfile) => {
                return Err(PostWindowFanoutError::PayloadShape);
            }
        }
        let expected_samples = source_axis
            .source_count()
            .checked_mul(SAMPLES_PER_SOURCE)
            .ok_or(PostWindowFanoutError::PayloadShape)?;
        if source_axis.transaction_id().programme_id() != &programme_id
            || source_axis.transaction_id().attempt_id() != attempt
            || source_axis.transaction_id() != render_identity.transaction_id()
            || source_axis.callback_index() != render_identity.callback_index()
        {
            return Err(PostWindowFanoutError::CallbackIdentityMismatch);
        }
        let (payload, payload_sha256) = payload.pack(expected_samples)?;
        Ok(Self {
            payload,
            lineage: PostWindowLineage {
                programme_id: Arc::new(programme_id),
                attempt,
                phase,
                boundary: if source_axis.source_count() == SOURCE_COUNT {
                    PostWindowBoundary::Installed48PostWindow48x3072
                } else {
                    PostWindowBoundary::ActiveSourceAxisPostWindow3072
                },
                payload_sha256,
                payload_byte_count: u64::try_from(expected_samples)
                    .unwrap_or(u64::MAX)
                    .saturating_mul(std::mem::size_of::<u32>() as u64),
                source_axis,
                render_stage_identity: Arc::new(RenderStageIdentity),
                render_identity,
                spatial_control_after_proposal_identity,
            },
        })
    }

    /// Consumes the proposal and shares its single immutable payload allocation between two views.
    pub fn fanout(self) -> (CurrentFeaturesAudioView, SpatialAudioPostWindowView) {
        let PostWindowRenderProposal { payload, lineage } = self;
        let spatial_audio_payload = Arc::clone(&payload);
        let spatial_audio_lineage = lineage.clone();
        (
            CurrentFeaturesAudioView { payload, lineage },
            SpatialAudioPostWindowView {
                payload: spatial_audio_payload,
                lineage: spatial_audio_lineage,
            },
        )
    }
}

impl CurrentFeaturesAudioView {
    pub(super) fn programme_id(&self) -> &SourceFlagsProgrammeId {
        self.lineage.programme_id.as_ref()
    }

    pub(super) fn attempt(&self) -> SourceFlagsAttempt {
        self.lineage.attempt
    }

    pub(super) fn transaction_id(&self) -> &CallbackLineageIdentity {
        self.lineage.render_identity.transaction_id()
    }

    pub(super) fn callback_index(&self) -> FrontendCallbackIndex {
        self.lineage.render_identity.callback_index()
    }

    pub(super) fn callback_phase(&self) -> CallbackPhase {
        self.lineage.phase
    }

    pub(super) fn profile_identity(&self) -> EncodingProfile {
        self.lineage.render_identity.profile_identity()
    }

    pub(super) fn provider_lineage(&self) -> SpatialControlProviderLineage {
        self.lineage.render_identity.provider_lineage()
    }

    pub(super) fn before_generation(&self) -> u64 {
        self.lineage.render_identity.before_generation()
    }

    pub(super) fn before_digest(&self) -> SpatialControlDigest {
        self.lineage.render_identity.before_digest()
    }

    pub(super) const fn boundary(&self) -> PostWindowBoundary {
        self.lineage.boundary
    }

    pub(super) fn payload_sha256(&self) -> AudioPayloadSha256 {
        self.lineage.payload_sha256
    }

    pub(super) fn payload_byte_count(&self) -> u64 {
        self.lineage.payload_byte_count
    }

    pub(super) fn source_axis(&self) -> &SourceAxisBinding {
        &self.lineage.source_axis
    }

    pub(super) fn render_stage_identity(&self) -> &Arc<RenderStageIdentity> {
        &self.lineage.render_stage_identity
    }

    pub(super) fn spatial_control_after_proposal_identity(
        &self,
    ) -> Option<&Arc<SpatialControlJoinMetadata>> {
        self.lineage
            .spatial_control_after_proposal_identity
            .as_ref()
    }

    pub(super) fn spatial_control_render_identity(&self) -> &Arc<SpatialControlRenderIdentity> {
        &self.lineage.render_identity
    }

    pub(super) fn sample_count(&self) -> usize {
        self.payload.len()
    }

    pub(super) fn source_samples(&self, source: CodecSourceIndex) -> Option<&[FiniteF32]> {
        source_sample_range(&self.payload, &self.lineage.source_axis, source)
    }
}

#[allow(dead_code)]
impl SpatialAudioPostWindowView {
    pub(super) fn programme_id(&self) -> &SourceFlagsProgrammeId {
        self.lineage.programme_id.as_ref()
    }

    pub(super) fn attempt(&self) -> SourceFlagsAttempt {
        self.lineage.attempt
    }

    pub(super) fn transaction_id(&self) -> &CallbackLineageIdentity {
        self.lineage.render_identity.transaction_id()
    }

    pub(super) fn callback_index(&self) -> FrontendCallbackIndex {
        self.lineage.render_identity.callback_index()
    }

    pub(super) fn callback_phase(&self) -> CallbackPhase {
        self.lineage.phase
    }

    pub(super) fn profile_identity(&self) -> EncodingProfile {
        self.lineage.render_identity.profile_identity()
    }

    pub(super) fn provider_lineage(&self) -> SpatialControlProviderLineage {
        self.lineage.render_identity.provider_lineage()
    }

    pub(super) fn before_generation(&self) -> u64 {
        self.lineage.render_identity.before_generation()
    }

    pub(super) fn before_digest(&self) -> SpatialControlDigest {
        self.lineage.render_identity.before_digest()
    }

    pub(super) fn after_digest(&self) -> Option<SpatialControlDigest> {
        self.lineage
            .spatial_control_after_proposal_identity
            .as_ref()
            .map(|identity| identity.after_digest())
    }

    pub(super) const fn boundary(&self) -> PostWindowBoundary {
        self.lineage.boundary
    }

    pub(super) fn payload_sha256(&self) -> AudioPayloadSha256 {
        self.lineage.payload_sha256
    }

    pub(super) fn payload_byte_count(&self) -> u64 {
        self.lineage.payload_byte_count
    }

    pub(super) fn source_axis(&self) -> &SourceAxisBinding {
        &self.lineage.source_axis
    }

    pub(super) fn render_stage_identity(&self) -> &Arc<RenderStageIdentity> {
        &self.lineage.render_stage_identity
    }

    pub(super) fn spatial_control_after_proposal_identity(
        &self,
    ) -> Option<&Arc<SpatialControlJoinMetadata>> {
        self.lineage
            .spatial_control_after_proposal_identity
            .as_ref()
    }

    pub(super) fn spatial_control_render_identity(&self) -> &Arc<SpatialControlRenderIdentity> {
        &self.lineage.render_identity
    }

    pub(super) fn sample_count(&self) -> usize {
        self.payload.len()
    }

    pub(super) fn source_samples(&self, source: CodecSourceIndex) -> Option<&[FiniteF32]> {
        source_sample_range(&self.payload, &self.lineage.source_axis, source)
    }
}

fn source_sample_range<'a>(
    payload: &'a [FiniteF32],
    source_axis: &SourceAxisBinding,
    source: CodecSourceIndex,
) -> Option<&'a [FiniteF32]> {
    let ordinal = source_axis
        .source_ids()
        .binary_search_by_key(&source.value(), |candidate| candidate.value())
        .ok()?;
    let expected_samples = source_axis.source_count().checked_mul(SAMPLES_PER_SOURCE)?;
    if payload.len() != expected_samples {
        return None;
    }
    let start = ordinal.checked_mul(SAMPLES_PER_SOURCE)?;
    Some(&payload[start..start + SAMPLES_PER_SOURCE])
}

fn map_finite_error(_: FiniteF32Error) -> PostWindowFanoutError {
    PostWindowFanoutError::NonFinitePayload
}

#[cfg(test)]
pub(in crate::spatial) mod tests;
