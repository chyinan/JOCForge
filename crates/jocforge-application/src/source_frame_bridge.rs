// pattern: Functional Core
//! Binds admitted input, same-source F06ND/F13 proposals, and the selected F12 frame candidate.

pub use jocforge_domain::codec::{
    substream_composition::FrameMetadata,
    substream_topology::{BlockPartition, EmdfLocation, LfeOwner, SubstreamPlan},
};
use std::sync::Arc;

pub use jocforge_domain::codec::flat7x_d0_pcm_source::{
    Flat7xD0OverlapHistory, Flat7xD0PcmSourceExtent, Flat7xD0PcmSourceExtentOrigin,
};
pub use jocforge_domain::codec::{
    owner::{CodecOwnerProposal, CodecOwnerRoot, CodecOwnerStageError},
    source_frame_writer::SelectedSourceFrameCandidate,
};
pub use jocforge_domain::joc::seven_carrier_windows::SevenCarrierQmfState;
pub use jocforge_domain::profile::{Flat7xSceneMix, build_flat7x_provisional_source_role_map};
pub use jocforge_domain::transaction::CallbackLineageIdentity;
pub use jocforge_domain::{
    analysis::owner::AnalysisNumericPlanStage,
    drc::NoneDrcOwnerAfterProposal,
    joc::{
        coefficient_fitting::{
            CoefficientFitState, CoefficientFittingError, SevenCarrierCoefficientFitProposal,
        },
        emdf::metadata_owner::MetadataSourceProposal,
        fit_score::FitScoreProvider,
        seven_carrier_windows::SevenCarrierWindowSet,
    },
    spatial::spatial_audio_state::SelectedJocQmfProjection,
};

use jocforge_domain::{
    analysis::source_frame::{
        InstalledAudioProjectionError, SharedAnalysisIdentity, SharedAnalysisReceipt,
        SourcedInstalledAudioFrame, installed_audio_from_external_pcm_rows,
    },
    codec::{
        bap::BapParameters,
        published_emdf_binding::{PublishedEmdfBindingError, emdf_frame_input_for_source},
        source_frame_writer::{
            SelectedSourceFrameWriterError, prepare_selected_source_frame_candidate,
        },
    },
    joc::seven_carrier_windows::{
        SevenCarrierQmfSourceIdentity, SevenCarrierWindowError, SevenCarrierWindowProposal,
        stage_seven_carrier_windows,
    },
    profile::{
        Flat7xD0PcmRows, Flat7xI0D0TargetPlan, Flat7xI0PcmRows, Flat7xProvisionalSourcePcmView,
        Flat7xProvisionalSourceRoleMap, Flat7xSourceRoleMapError, ResolvedEncodingProfile,
        SevenCarrierPcmInput, project_flat7x_source_pcm_rows as project_profile_source_pcm_rows,
    },
    publication::OutputSourceAfterProposal,
    spatial::{QmfMathematicalFftProvider, QmfReceiverFunctionalProvider},
    timeline::{
        CodecSourceIndex, FrontendCallbackIndex, PublicationDisposition, publication_for_source,
        source_for_callback,
    },
    transaction::{AttemptId, CallbackTransactionId, ProgrammeId},
};

use crate::{
    PreparedJobInput,
    codec_source_bridge::{CodecSourceBridgeError, bind_selected_codec_bsi_source},
};

/// Failures while joining the current source's application-owned codec inputs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceFrameBridgeError {
    F15AdmissionRejected,
    AnalysisSharedReceiptMissing,
    MetadataSourceLineageMismatch,
    Flat7xSourceRoleMap(Flat7xSourceRoleMapError),
    Flat7xSourceRoleMapLineageMismatch,
    Flat7xI0SourceExtentMismatch,
    Flat7xI0Audio(InstalledAudioProjectionError),
    SevenCarrierSourceIdentityMismatch,
    SevenCarrierWindow(SevenCarrierWindowError),
    SevenCarrierCoefficientFitLineageMismatch,
    SevenCarrierCoefficientFit(CoefficientFittingError),
    F12EmdfCursorMissing,
    F12EmdfCursorUnexpected,
    CodecSource(CodecSourceBridgeError),
    PublishedEmdf(PublishedEmdfBindingError),
    FrameWriter(SelectedSourceFrameWriterError),
}

/// Source-generation-bound receipt for the replaceable Flat7x ADM-row role projection.
///
/// The map keeps physical PCM rows separate from I0 carrier roles and D0 `chanmap` locations.
/// Its row-to-role policy is provisional; the identity fields bind this exact projection to the
/// prepared input, attempt, callback, source transaction, and selected F07/F12 source generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xSourceRoleMapReceipt {
    prepared_identity: Arc<jocforge_domain::meter::prepared_job_identity::PreparedJobInputIdentity>,
    programme_id: ProgrammeId,
    attempt_id: AttemptId,
    callback_index: FrontendCallbackIndex,
    source_index: CodecSourceIndex,
    source_transaction_id: CallbackTransactionId,
    shared_analysis_identity: SharedAnalysisIdentity,
    target: Flat7xI0D0TargetPlan,
    role_map: Flat7xProvisionalSourceRoleMap,
}

impl Flat7xSourceRoleMapReceipt {
    pub const fn programme_id(&self) -> &ProgrammeId {
        &self.programme_id
    }

    pub const fn callback_index(&self) -> FrontendCallbackIndex {
        self.callback_index
    }

    pub const fn attempt_id(&self) -> AttemptId {
        self.attempt_id
    }

    pub const fn source_index(&self) -> CodecSourceIndex {
        self.source_index
    }

    pub fn source_transaction_id(&self) -> &CallbackTransactionId {
        &self.source_transaction_id
    }

    pub const fn target(&self) -> Flat7xI0D0TargetPlan {
        self.target
    }

    pub const fn role_map(&self) -> &Flat7xProvisionalSourceRoleMap {
        &self.role_map
    }

    pub const fn shared_analysis_identity(&self) -> &SharedAnalysisIdentity {
        &self.shared_analysis_identity
    }

    pub fn is_bound_to_source(
        &self,
        prepared: &PreparedJobInput,
        programme_id: &ProgrammeId,
        attempt_id: AttemptId,
        callback_lineage: &CallbackLineageIdentity,
        source_index: CodecSourceIndex,
        source_transaction_id: &CallbackTransactionId,
    ) -> bool {
        let identity_capability = prepared.domain_identity_capability();
        let source_key = self.shared_analysis_identity.source_stage_key();
        &self.programme_id == programme_id
            && prepared.programme_id() == programme_id
            && self.attempt_id == attempt_id
            && callback_lineage.programme_id() == programme_id
            && callback_lineage.attempt_id() == attempt_id
            && callback_lineage.callback_index() == self.callback_index
            && self.source_index == source_index
            && &self.source_transaction_id == source_transaction_id
            && self.shared_analysis_identity.source_index() == source_index
            && source_key.attempt_id() == attempt_id
            && source_key.transaction_id() == source_transaction_id
            && source_key.source_index() == source_index
            && source_key
                .prepared_job_input_identity()
                .is_some_and(|identity| Arc::ptr_eq(identity, &identity_capability))
            && Arc::ptr_eq(&self.prepared_identity, &identity_capability)
            && usize::from(self.role_map.physical_row_count())
                == usize::from(prepared.configuration().wave().channels())
    }
}

/// Same-source projection of the actual callback PCM rows through the provisional role map.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xSourcePcmProjection<'a> {
    role_map_receipt: Flat7xSourceRoleMapReceipt,
    source_extent: Flat7xD0PcmSourceExtent,
    pcm_view: Flat7xProvisionalSourcePcmView<'a>,
}

/// Flat7x's provisional six-row I0 source, routed into the existing F07 external lane order.
#[derive(Debug, Eq, PartialEq)]
pub struct Flat7xI0AnalysisInput {
    role_map: Flat7xProvisionalSourceRoleMap,
    source_extent: Flat7xD0PcmSourceExtent,
    installed_audio: SourcedInstalledAudioFrame,
}

impl Flat7xI0AnalysisInput {
    pub const fn role_map(&self) -> &Flat7xProvisionalSourceRoleMap {
        &self.role_map
    }

    pub const fn source_extent(&self) -> Flat7xD0PcmSourceExtent {
        self.source_extent
    }

    pub const fn installed_audio(&self) -> &SourcedInstalledAudioFrame {
        &self.installed_audio
    }
}

/// Builds the provisional Flat7x I0 row selection before F07-F10 analysis starts.
///
/// The source rows are mapped under `Flat7xProvisionalSourceRoleMap::assumption_id`; their I0
/// carrier order `[L, C, R, Ls, Rs, LFE]` is reordered into F07's existing external order
/// `[L, R, C, LFE, Ls, Rs]`. The selected five-point-one profile does not use this route.
pub fn build_flat7x_i0_analysis_input(
    prepared: &PreparedJobInput,
    target: Flat7xI0D0TargetPlan,
    source_index: CodecSourceIndex,
    source_extent: Flat7xD0PcmSourceExtent,
    physical_pcm_rows: &[Vec<u32>],
) -> Result<Flat7xI0AnalysisInput, SourceFrameBridgeError> {
    let role_map = build_flat7x_provisional_source_role_map(prepared.graph().graph(), target)
        .map_err(SourceFrameBridgeError::Flat7xSourceRoleMap)?;
    if source_extent.source_index() != source_index {
        return Err(SourceFrameBridgeError::Flat7xI0SourceExtentMismatch);
    }
    if usize::from(role_map.physical_row_count())
        != usize::from(prepared.configuration().wave().channels())
    {
        return Err(SourceFrameBridgeError::Flat7xSourceRoleMapLineageMismatch);
    }
    let pcm_view = project_profile_source_pcm_rows(&role_map, physical_pcm_rows)
        .map_err(SourceFrameBridgeError::Flat7xSourceRoleMap)?;
    let installed_audio = installed_audio_from_flat7x_i0_rows(source_index, pcm_view.i0().rows())
        .map_err(SourceFrameBridgeError::Flat7xI0Audio)?;
    Ok(Flat7xI0AnalysisInput {
        role_map,
        source_extent,
        installed_audio,
    })
}

/// Checks that the I0 analysis rows and the D0/JOC projection came from one validated sample window.
pub fn validate_flat7x_i0_projection_extent(
    i0_extent: Flat7xD0PcmSourceExtent,
    projection_extent: Flat7xD0PcmSourceExtent,
) -> Result<(), SourceFrameBridgeError> {
    if i0_extent == projection_extent {
        Ok(())
    } else {
        Err(SourceFrameBridgeError::Flat7xI0SourceExtentMismatch)
    }
}

/// Packs already selected Flat7x I0 roles into F07's established external lane order.
pub fn installed_audio_from_flat7x_i0_rows(
    source_index: CodecSourceIndex,
    i0_rows: [&[u32]; 6],
) -> Result<SourcedInstalledAudioFrame, InstalledAudioProjectionError> {
    installed_audio_from_external_pcm_rows(
        source_index,
        [
            i0_rows[0], i0_rows[2], i0_rows[1], i0_rows[5], i0_rows[3], i0_rows[4],
        ],
    )
}

impl<'a> Flat7xSourcePcmProjection<'a> {
    pub fn from_scene_mix(
        receipt: Flat7xSourceRoleMapReceipt,
        extent: Flat7xD0PcmSourceExtent,
        mix: &'a Flat7xSceneMix,
    ) -> Result<Self, SourceFrameBridgeError> {
        if receipt.role_map() != mix.role_map()
            || receipt.source_index() != extent.source_index()
            || receipt.callback_index() != extent.callback_index()
        {
            return Err(SourceFrameBridgeError::Flat7xSourceRoleMapLineageMismatch);
        }
        Ok(Self {
            role_map_receipt: receipt,
            source_extent: extent,
            pcm_view: mix.pcm_view(),
        })
    }

    pub const fn role_map_receipt(&self) -> &Flat7xSourceRoleMapReceipt {
        &self.role_map_receipt
    }

    pub const fn source_extent(&self) -> Flat7xD0PcmSourceExtent {
        self.source_extent
    }

    pub const fn i0_rows(&self) -> Flat7xI0PcmRows<'a> {
        self.pcm_view.i0()
    }

    pub const fn d0_rows(&self) -> Flat7xD0PcmRows<'a> {
        self.pcm_view.d0()
    }

    pub const fn seven_carrier_pcm_input(&self) -> SevenCarrierPcmInput<'a> {
        self.pcm_view.seven_carrier_input()
    }

    pub const fn physical_row_count(&self) -> u16 {
        self.pcm_view.physical_row_count()
    }
}

/// Source-bound, noncommitting QMF windows and history after-value for the seven ADM roles.
#[must_use]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xSevenCarrierWindowCandidate {
    role_map_receipt: Flat7xSourceRoleMapReceipt,
    source_extent: Flat7xD0PcmSourceExtent,
    qmf: SevenCarrierWindowProposal,
}

impl Flat7xSevenCarrierWindowCandidate {
    pub const fn role_map_receipt(&self) -> &Flat7xSourceRoleMapReceipt {
        &self.role_map_receipt
    }

    pub const fn source_extent(&self) -> Flat7xD0PcmSourceExtent {
        self.source_extent
    }

    pub const fn windows(&self) -> &SevenCarrierWindowSet {
        self.qmf.windows()
    }

    pub const fn after_state(&self) -> &SevenCarrierQmfState {
        self.qmf.after_state()
    }

    pub fn is_bound_to_projection(&self, projection: &Flat7xSourcePcmProjection<'_>) -> bool {
        let receipt = projection.role_map_receipt();
        let identity = self.windows().source_identity();
        let shared = receipt.shared_analysis_identity();
        self.role_map_receipt == *receipt
            && self.source_extent == projection.source_extent()
            && identity.callback_lineage().programme_id() == receipt.programme_id()
            && identity.callback_lineage().attempt_id() == receipt.attempt_id()
            && identity.callback_lineage().callback_index() == receipt.callback_index()
            && identity.source_transaction_id() == receipt.source_transaction_id()
            && identity.source_index() == receipt.source_index()
            && identity.analysis_generation() == shared.analysis_after_generation()
            && self.windows().role_bindings() == receipt.role_map().joc_carrier_rows()
    }

    pub const fn production_allowed(&self) -> bool {
        false
    }
}

/// Builds seven same-source raw QMF windows from an admitted ADM PCM projection.
pub fn stage_flat7x_seven_carrier_windows(
    projection: &Flat7xSourcePcmProjection<'_>,
    before: &SevenCarrierQmfState,
    functional_provider: &QmfReceiverFunctionalProvider,
    fft_provider: &QmfMathematicalFftProvider,
) -> Result<Flat7xSevenCarrierWindowCandidate, SourceFrameBridgeError> {
    let receipt = projection.role_map_receipt();
    let shared = receipt.shared_analysis_identity();
    let source_key = shared.source_stage_key();
    if source_key.attempt_id() != receipt.attempt_id()
        || source_key.transaction_id() != receipt.source_transaction_id()
        || source_key.source_index() != receipt.source_index()
        || shared.source_index() != receipt.source_index()
        || projection.source_extent().callback_index() != receipt.callback_index()
        || projection.source_extent().source_index() != receipt.source_index()
    {
        return Err(SourceFrameBridgeError::SevenCarrierSourceIdentityMismatch);
    }
    let source_identity = SevenCarrierQmfSourceIdentity::new(
        CallbackLineageIdentity::new(
            receipt.programme_id().clone(),
            receipt.attempt_id(),
            receipt.callback_index(),
        ),
        receipt.source_transaction_id().clone(),
        receipt.source_index(),
        shared.analysis_after_generation(),
    )
    .map_err(SourceFrameBridgeError::SevenCarrierWindow)?;
    let qmf = stage_seven_carrier_windows(
        projection.seven_carrier_pcm_input(),
        source_identity,
        before,
        functional_provider,
        fft_provider,
    )
    .map_err(SourceFrameBridgeError::SevenCarrierWindow)?;
    Ok(Flat7xSevenCarrierWindowCandidate {
        role_map_receipt: receipt.clone(),
        source_extent: projection.source_extent(),
        qmf,
    })
}

/// Source-bound C=7 coefficient-fit candidate over same-source target-slot and ADM-carrier windows.
#[must_use]
#[derive(Clone, Debug, PartialEq)]
pub struct Flat7xSevenCarrierCoefficientCandidate {
    carrier_windows: Flat7xSevenCarrierWindowCandidate,
    fit: SevenCarrierCoefficientFitProposal,
}

impl Flat7xSevenCarrierCoefficientCandidate {
    pub const fn carrier_windows(&self) -> &Flat7xSevenCarrierWindowCandidate {
        &self.carrier_windows
    }

    pub const fn fit(&self) -> &SevenCarrierCoefficientFitProposal {
        &self.fit
    }

    pub const fn rows(&self) -> &jocforge_domain::joc::coefficient_fitting::SevenCarrierFitRows {
        self.fit.rows()
    }

    pub const fn production_allowed(&self) -> bool {
        false
    }
}

/// Fits the target-slot windows only when the seven-carrier PCM and spatial projections share
/// programme, attempt, callback, source, transaction and analysis generation.
pub fn stage_flat7x_seven_carrier_coefficient_fit(
    profile: ResolvedEncodingProfile,
    fit_before: &CoefficientFitState,
    target_projection: &SelectedJocQmfProjection,
    carrier_candidate: &Flat7xSevenCarrierWindowCandidate,
    qmf_provider: &QmfReceiverFunctionalProvider,
    score_provider: &FitScoreProvider,
) -> Result<Flat7xSevenCarrierCoefficientCandidate, SourceFrameBridgeError> {
    let role_receipt = carrier_candidate.role_map_receipt();
    let shared_analysis = role_receipt.shared_analysis_identity();
    let source_key = shared_analysis.source_stage_key();
    let carrier_identity = carrier_candidate.windows().source_identity();
    let expected_callback_lineage = CallbackLineageIdentity::new(
        role_receipt.programme_id().clone(),
        role_receipt.attempt_id(),
        role_receipt.callback_index(),
    );
    if source_key.attempt_id() != role_receipt.attempt_id()
        || source_key.transaction_id() != role_receipt.source_transaction_id()
        || source_key.source_index() != role_receipt.source_index()
        || shared_analysis.source_index() != role_receipt.source_index()
        || carrier_identity.callback_lineage() != &expected_callback_lineage
        || carrier_identity.source_transaction_id() != role_receipt.source_transaction_id()
        || carrier_identity.source_index() != role_receipt.source_index()
        || carrier_identity.analysis_generation() != shared_analysis.analysis_after_generation()
        || target_projection.transaction_id() != &expected_callback_lineage
        || target_projection.source_index() != role_receipt.source_index()
        || role_receipt.source_index().dispatch().ok() != Some(target_projection.dispatch())
        || carrier_candidate.source_extent().callback_index() != role_receipt.callback_index()
        || carrier_candidate.source_extent().source_index() != role_receipt.source_index()
        || carrier_candidate.windows().role_bindings() != role_receipt.role_map().joc_carrier_rows()
    {
        return Err(SourceFrameBridgeError::SevenCarrierCoefficientFitLineageMismatch);
    }
    let fit =
        jocforge_domain::joc::coefficient_fitting::stage_seven_carrier_coefficient_fit_from_qmf(
            profile,
            fit_before,
            target_projection,
            carrier_candidate.windows(),
            carrier_candidate.after_state(),
            qmf_provider,
            score_provider,
        )
        .map_err(SourceFrameBridgeError::SevenCarrierCoefficientFit)?;
    Ok(Flat7xSevenCarrierCoefficientCandidate {
        carrier_windows: carrier_candidate.clone(),
        fit,
    })
}

/// Builds the profile-specific provisional ADM-row map and binds it to one already staged
/// same-source analysis result. This is a value-only producer seam; it does not install state.
pub fn bind_flat7x_source_role_map(
    prepared: &PreparedJobInput,
    target: Flat7xI0D0TargetPlan,
    callback_lineage: &CallbackLineageIdentity,
    source_index: CodecSourceIndex,
    source_transaction_id: &CallbackTransactionId,
    shared_analysis_identity: &SharedAnalysisIdentity,
) -> Result<Flat7xSourceRoleMapReceipt, SourceFrameBridgeError> {
    let prepared_identity = prepared.domain_identity_capability();
    let role_map = build_flat7x_provisional_source_role_map(prepared.graph().graph(), target)
        .map_err(SourceFrameBridgeError::Flat7xSourceRoleMap)?;
    if callback_lineage.programme_id() != prepared.programme_id()
        || usize::from(role_map.physical_row_count())
            != usize::from(prepared.configuration().wave().channels())
    {
        return Err(SourceFrameBridgeError::Flat7xSourceRoleMapLineageMismatch);
    }

    bind_rendered_source_role_map(
        prepared_identity,
        target,
        callback_lineage,
        source_index,
        source_transaction_id,
        shared_analysis_identity,
        role_map,
    )
}

/// Binds the seven rendered carrier lanes to the fixed scene and this source's analysis.
pub fn bind_pcm_source_role_map(
    input: &Arc<jocforge_domain::meter::prepared_job_identity::PreparedJobInputIdentity>,
    target: Flat7xI0D0TargetPlan,
    callback: &CallbackLineageIdentity,
    transaction: &CallbackTransactionId,
    shared: &SharedAnalysisIdentity,
) -> Result<Flat7xSourceRoleMapReceipt, SourceFrameBridgeError> {
    let scene = input
        .pcm_scene()
        .ok_or(SourceFrameBridgeError::Flat7xSourceRoleMapLineageMismatch)?;
    let map = jocforge_domain::profile::build_fixed_channel_source_role_map(scene, target)
        .map_err(SourceFrameBridgeError::Flat7xSourceRoleMap)?;
    bind_rendered_source_role_map(
        Arc::clone(input),
        target,
        callback,
        shared.source_index(),
        transaction,
        shared,
        map,
    )
}

fn bind_rendered_source_role_map(
    prepared_identity: Arc<jocforge_domain::meter::prepared_job_identity::PreparedJobInputIdentity>,
    target: Flat7xI0D0TargetPlan,
    callback_lineage: &CallbackLineageIdentity,
    source_index: CodecSourceIndex,
    source_transaction_id: &CallbackTransactionId,
    shared_analysis_identity: &SharedAnalysisIdentity,
    role_map: Flat7xProvisionalSourceRoleMap,
) -> Result<Flat7xSourceRoleMapReceipt, SourceFrameBridgeError> {
    let source_key = shared_analysis_identity.source_stage_key();
    if callback_lineage.attempt_id() != source_key.attempt_id()
        || source_for_callback(callback_lineage.callback_index()) != Some(source_index)
        || source_index != shared_analysis_identity.source_index()
        || source_key.source_index() != source_index
        || source_key.transaction_id() != source_transaction_id
        || source_key
            .prepared_job_input_identity()
            .is_none_or(|identity| !Arc::ptr_eq(identity, &prepared_identity))
    {
        return Err(SourceFrameBridgeError::Flat7xSourceRoleMapLineageMismatch);
    }
    Ok(Flat7xSourceRoleMapReceipt {
        prepared_identity,
        programme_id: callback_lineage.programme_id().clone(),
        attempt_id: source_key.attempt_id(),
        callback_index: callback_lineage.callback_index(),
        source_index,
        source_transaction_id: source_transaction_id.clone(),
        shared_analysis_identity: shared_analysis_identity.clone(),
        target,
        role_map,
    })
}

/// Projects this callback's physical PCM rows and retains their source-bound role receipt for
/// downstream I0/D0 producer stages.
#[expect(
    clippy::too_many_arguments,
    reason = "Each source, callback, role, extent, and PCM input remains separately typed"
)]
pub fn build_flat7x_source_pcm_projection<'a>(
    prepared: &PreparedJobInput,
    target: Flat7xI0D0TargetPlan,
    callback_lineage: &CallbackLineageIdentity,
    source_index: CodecSourceIndex,
    source_transaction_id: &CallbackTransactionId,
    shared_analysis_identity: &SharedAnalysisIdentity,
    source_extent: Flat7xD0PcmSourceExtent,
    physical_pcm_rows: &'a [Vec<u32>],
) -> Result<Flat7xSourcePcmProjection<'a>, SourceFrameBridgeError> {
    if source_extent.callback_index() != callback_lineage.callback_index()
        || source_extent.source_index() != source_index
    {
        return Err(SourceFrameBridgeError::Flat7xSourceRoleMapLineageMismatch);
    }
    let role_map_receipt = bind_flat7x_source_role_map(
        prepared,
        target,
        callback_lineage,
        source_index,
        source_transaction_id,
        shared_analysis_identity,
    )?;
    let pcm_view = project_profile_source_pcm_rows(role_map_receipt.role_map(), physical_pcm_rows)
        .map_err(SourceFrameBridgeError::Flat7xSourceRoleMap)?;
    Ok(Flat7xSourcePcmProjection {
        role_map_receipt,
        source_extent,
        pcm_view,
    })
}

/// Prepares a selected F12 frame candidate using the BAP value retained by this request's F15
/// admission. The caller supplies the same-source Analysis, DRC and Metadata proposals produced
/// by the approved callback stages; this bridge adds no codec behavior or owner commit.
pub fn prepare_admitted_source_frame<'a>(
    prepared: &PreparedJobInput,
    admitted_plan: &crate::output_publication::AdmittedProductionPlan,
    analysis_stage: &'a mut AnalysisNumericPlanStage,
    drc_after: &NoneDrcOwnerAfterProposal,
    metadata: &'a MetadataSourceProposal,
) -> Result<SelectedSourceFrameCandidate<'a>, SourceFrameBridgeError> {
    if !admitted_plan.is_bound_to(prepared) {
        return Err(SourceFrameBridgeError::F15AdmissionRejected);
    }
    let bap_parameters = Arc::new(admitted_plan.source_providers().bap().clone());
    prepare_source_frame_from_proposals(
        prepared,
        analysis_stage,
        drc_after,
        metadata,
        bap_parameters,
    )
}

/// Binds real production proposals for one source into a complete, noncommitting F12 candidate.
///
/// The metadata proposal is required for suppressed sources too: those sources still advance
/// F13's producer/timer/queue state even though they carry no published EMDF or AU. This function
/// validates that receipt against the exact `SharedAnalysisReceipt`, then delegates BSI/EMDF
/// validation and candidate assembly to the existing typed bridges. It performs no owner commit,
/// root swap, output append, or filesystem operation.
pub fn prepare_source_frame_from_proposals<'a>(
    prepared: &PreparedJobInput,
    analysis_stage: &'a mut AnalysisNumericPlanStage,
    drc_after: &NoneDrcOwnerAfterProposal,
    metadata: &'a MetadataSourceProposal,
    bap_parameters: Arc<BapParameters>,
) -> Result<SelectedSourceFrameCandidate<'a>, SourceFrameBridgeError> {
    let shared_analysis = analysis_stage
        .shared_analysis()
        .ok_or(SourceFrameBridgeError::AnalysisSharedReceiptMissing)?;
    let bsi = bind_selected_codec_bsi_source(prepared, shared_analysis, drc_after)
        .map_err(SourceFrameBridgeError::CodecSource)?;
    prepare_frame_for_source(
        prepared.programme_id(),
        &prepared.domain_identity_capability(),
        prepared.configuration().selected_profile().codec_rate(),
        analysis_stage,
        drc_after,
        metadata,
        &bsi,
        bap_parameters,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Every staged owner and its programme identity cross the same F12 boundary"
)]
pub(crate) fn prepare_frame_for_source<'a>(
    programme: &ProgrammeId,
    identity: &Arc<jocforge_domain::meter::prepared_job_identity::PreparedJobInputIdentity>,
    codec_rate: jocforge_domain::profile::CodecRateProfile,
    analysis_stage: &'a mut AnalysisNumericPlanStage,
    drc_after: &NoneDrcOwnerAfterProposal,
    metadata: &'a MetadataSourceProposal,
    bsi: &jocforge_domain::codec::selected_frame_trial::SelectedBsiInput,
    bap_parameters: Arc<BapParameters>,
) -> Result<SelectedSourceFrameCandidate<'a>, SourceFrameBridgeError> {
    let shared = analysis_stage
        .shared_analysis()
        .ok_or(SourceFrameBridgeError::AnalysisSharedReceiptMissing)?;
    validate_metadata_source_lineage(programme, identity, shared, drc_after, metadata)?;
    let emdf =
        emdf_frame_input_for_source(metadata.parsed_container(), shared, programme, identity)
            .map_err(SourceFrameBridgeError::PublishedEmdf)?;
    let candidate = prepare_selected_source_frame_candidate(
        analysis_stage,
        codec_rate,
        bsi,
        &emdf,
        bap_parameters,
    )
    .map_err(SourceFrameBridgeError::FrameWriter)?;
    validate_f12_emdf_cursor(&candidate)?;
    Ok(candidate)
}

fn validate_f12_emdf_cursor(
    candidate: &SelectedSourceFrameCandidate<'_>,
) -> Result<(), SourceFrameBridgeError> {
    use jocforge_domain::codec::selected_frame_trial::EmdfFrameInput;

    let published = matches!(candidate.emdf_input(), EmdfFrameInput::Published(_));
    validate_f12_cursor_shape(published, candidate.frame().emdf_container_start())
}

fn validate_f12_cursor_shape(
    published: bool,
    cursor: Option<jocforge_domain::codec::bitio::FrameBitCursor>,
) -> Result<(), SourceFrameBridgeError> {
    match (published, cursor) {
        (false, None) | (true, Some(_)) => Ok(()),
        (false, Some(_)) => Err(SourceFrameBridgeError::F12EmdfCursorUnexpected),
        (true, None) => Err(SourceFrameBridgeError::F12EmdfCursorMissing),
    }
}

/// Stages the codec-owner proposal from the exact F12 candidate and its output disposition.
///
/// The short flags are taken from the retained numeric plan that produced this candidate. A
/// published source therefore needs the matching durable output after-proposal; suppressed
/// sources pass no output proposal. The function only stages an immutable proposal and leaves
/// installation to the parent callback transaction.
pub fn stage_codec_owner_after_source_frame(
    codec_owner: &CodecOwnerRoot,
    candidate: &SelectedSourceFrameCandidate<'_>,
    output_after: Option<&OutputSourceAfterProposal>,
) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
    let short_flags = candidate.codec_short_flags();
    let accepted_frame = candidate.accepted_codec_frame();
    codec_owner.stage_source(&accepted_frame, &short_flags, output_after)
}

/// Stages the Codec owner with the source's Flat7x overlap-history after-value.
pub fn stage_codec_owner_after_source_frame_with_d0_history(
    codec_owner: &CodecOwnerRoot,
    candidate: &SelectedSourceFrameCandidate<'_>,
    output_after: Option<&OutputSourceAfterProposal>,
    d0_history_after: &Flat7xD0OverlapHistory,
) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
    let short_flags = candidate.codec_short_flags();
    let accepted_frame = candidate.accepted_codec_frame();
    codec_owner.stage_source_with_d0_overlap_history(
        &accepted_frame,
        &short_flags,
        output_after,
        Some(d0_history_after),
    )
}

/// Stages Codec state for the exact Flat7x I0+D0 pair after its durable aggregate append.
pub fn stage_codec_owner_after_flat7x_pair(
    codec_owner: &CodecOwnerRoot,
    source_candidate: &SelectedSourceFrameCandidate<'_>,
    i0_frame: &crate::flat7x_pair_source::Flat7xPairI0FrameCandidate,
    d0_frame: &crate::flat7x_pair_source::Flat7xPairD0PcmFrameCandidate,
    output_after: &OutputSourceAfterProposal,
    d0_history_after: &Flat7xD0OverlapHistory,
) -> Result<CodecOwnerProposal, CodecOwnerStageError> {
    let source_identity = source_candidate.numeric_plan_receipt().identity();
    if source_identity != i0_frame.source_identity()
        || source_identity
            != d0_frame
                .source_role_map_receipt()
                .shared_analysis_identity()
    {
        return Err(CodecOwnerStageError::DurableAppendMismatch);
    }
    let source_key = source_identity.source_stage_key();
    let accepted_frame = jocforge_domain::codec::owner::AcceptedCodecFrame::from_flat7x_pair(
        source_identity.source_index(),
        source_key.attempt_id(),
        i0_frame.i0_frame().frame_bytes(),
        d0_frame.frame_candidate().frame().frame_bytes(),
        i0_frame.target(),
    )?;
    let proposal = codec_owner.stage_source_with_d0_overlap_history(
        &accepted_frame,
        &source_candidate.codec_short_flags(),
        Some(output_after),
        Some(d0_history_after),
    )?;
    let generation_receipt = d0_frame
        .block2_placement_receipt()
        .source_generation_receipt();
    if proposal.source_index() != generation_receipt.source_index() {
        return Err(CodecOwnerStageError::SourceIdentityMismatch);
    }
    if proposal.after_state().generation() != generation_receipt.codec_owner_after_generation() {
        return Err(CodecOwnerStageError::GenerationMismatch);
    }
    Ok(proposal)
}

fn validate_metadata_source_lineage(
    programme: &ProgrammeId,
    identity: &Arc<jocforge_domain::meter::prepared_job_identity::PreparedJobInputIdentity>,
    shared_analysis: &SharedAnalysisReceipt,
    drc_after: &NoneDrcOwnerAfterProposal,
    metadata: &MetadataSourceProposal,
) -> Result<(), SourceFrameBridgeError> {
    let shared = shared_analysis.identity();
    let source_key = shared.source_stage_key();
    let source_index = shared.source_index();
    let metadata_receipt = metadata.receipt();
    let expected_dispatch = source_index
        .dispatch()
        .map_err(|_| SourceFrameBridgeError::MetadataSourceLineageMismatch)?;
    let expected_au = match publication_for_source(source_index)
        .map_err(|_| SourceFrameBridgeError::MetadataSourceLineageMismatch)?
    {
        PublicationDisposition::Suppressed { .. } => None,
        PublicationDisposition::Published(consumption) => Some(consumption.au),
    };
    let metadata_callback = metadata_receipt.transaction_id();
    let metadata_id1 = metadata.id1_configuration();
    let Some(drc_prepared_identity) = drc_after.prepared_job_input_identity() else {
        return Err(SourceFrameBridgeError::MetadataSourceLineageMismatch);
    };
    let Some(analysis_prepared_identity) = shared.prepared_job_input_identity() else {
        return Err(SourceFrameBridgeError::MetadataSourceLineageMismatch);
    };

    if metadata_receipt.programme_id() != programme
        || metadata_callback.programme_id() != programme
        || metadata_receipt.attempt() != source_key.attempt_id()
        || metadata_callback.attempt_id() != source_key.attempt_id()
        || metadata_callback != drc_after.callback_identity()
        || source_for_callback(metadata_callback.callback_index()) != Some(source_index)
        || metadata_receipt.source_index() != source_index
        || metadata_receipt.dispatch() != expected_dispatch
        || metadata_receipt.au_index() != expected_au
        || metadata_receipt.consumer_transaction_id() != Some(source_key.transaction_id())
        || !Arc::ptr_eq(drc_prepared_identity, identity)
        || !Arc::ptr_eq(analysis_prepared_identity, identity)
        || metadata_id1.programme_id() != programme
        || metadata_id1.attempt() != source_key.attempt_id()
        || metadata_id1.source_identity_sha256() != identity.resource().input_sha256()
        || metadata_id1.config_sha256() != identity.normalized_configuration().config_sha256()
        || metadata_id1.origin() != drc_after.metadata_origin()
    {
        return Err(SourceFrameBridgeError::MetadataSourceLineageMismatch);
    }

    let proposal_transaction = metadata.consumer_transaction_id();
    let proposal_has_published_container = metadata.parsed_container().is_some();
    let proposal_has_emdf_bytes = metadata.emdf().is_some();
    if proposal_transaction != Some(source_key.transaction_id())
        || proposal_has_published_container != expected_au.is_some()
        || proposal_has_emdf_bytes != expected_au.is_some()
    {
        return Err(SourceFrameBridgeError::MetadataSourceLineageMismatch);
    }

    Ok(())
}

#[cfg(test)]
mod integrity_cursor_tests {
    use super::*;
    use jocforge_domain::codec::bitio::FrameBitCursor;
    use jocforge_domain::timeline::CodecSourceIndex;

    #[test]
    fn published_f12_cursor_must_be_present_but_may_be_bit_aligned() {
        assert_eq!(
            validate_f12_cursor_shape(true, Some(FrameBitCursor::new(24))),
            Ok(())
        );
        assert_eq!(
            validate_f12_cursor_shape(true, Some(FrameBitCursor::new(25))),
            Ok(())
        );
        assert_eq!(
            validate_f12_cursor_shape(true, None),
            Err(SourceFrameBridgeError::F12EmdfCursorMissing)
        );
    }

    #[test]
    fn absent_f12_payload_has_no_carrier_cursor() {
        assert_eq!(validate_f12_cursor_shape(false, None), Ok(()));
        assert_eq!(
            validate_f12_cursor_shape(false, Some(FrameBitCursor::new(24))),
            Err(SourceFrameBridgeError::F12EmdfCursorUnexpected)
        );
    }

    #[test]
    fn flat7x_i0_role_rows_enter_f07_in_external_lane_order() {
        let role_rows: [Vec<u32>; 6] = std::array::from_fn(|role| {
            (0..1_536)
                .map(|sample| ((role * 1_536 + sample) as f32).to_bits())
                .collect::<Vec<_>>()
        });
        let installed = installed_audio_from_flat7x_i0_rows(
            CodecSourceIndex::new(11),
            std::array::from_fn(|role| role_rows[role].as_slice()),
        )
        .unwrap();
        let expected_role_by_external_lane = [0, 2, 1, 5, 3, 4];

        for (lane, role) in expected_role_by_external_lane.into_iter().enumerate() {
            assert_eq!(
                installed.audio()[lane][0][0],
                ((role * 1_536) as f32).to_bits()
            );
            assert_eq!(
                installed.audio()[lane][5][255],
                ((role * 1_536 + 1_535) as f32).to_bits()
            );
        }
    }
}

#[cfg(test)]
mod flat7x_i0_extent_tests {
    use super::{SourceFrameBridgeError, validate_flat7x_i0_projection_extent};
    use jocforge_domain::codec::flat7x_d0_pcm_source::Flat7xD0PcmSourceExtent;
    use jocforge_domain::timeline::{AdmSampleIndex, CodecSourceIndex, FrontendCallbackIndex};

    fn reader_extent(source: u64, callback: u32) -> Flat7xD0PcmSourceExtent {
        Flat7xD0PcmSourceExtent::new(
            CodecSourceIndex::new(source),
            FrontendCallbackIndex::new(callback),
            AdmSampleIndex::new(u64::from(callback) * 1_536),
            1_536,
            0,
        )
        .unwrap()
    }

    #[test]
    fn i0_and_projection_require_the_same_validated_sample_extent() {
        let i0_extent = reader_extent(0, 2);
        assert_eq!(
            validate_flat7x_i0_projection_extent(i0_extent, i0_extent),
            Ok(())
        );
        assert_eq!(
            validate_flat7x_i0_projection_extent(i0_extent, reader_extent(1, 3)),
            Err(SourceFrameBridgeError::Flat7xI0SourceExtentMismatch)
        );
    }
}
