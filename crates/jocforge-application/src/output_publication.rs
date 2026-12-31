// pattern: Imperative Shell
//! Joins the current metadata and complete-frame proposals into one output-owner proposal.

pub use jocforge_domain::profile::EmdfCarriageProfile;
use jocforge_domain::profile::{Flat7xI0D0TargetPlan, ResolvedEncodingProfile};
use jocforge_domain::publication::OutputProvider;
use jocforge_domain::{
    codec::{
        owner::AcceptedCodecFrame,
        published_emdf_binding::emdf_frame_input_for_source,
        selected_main_q_search::{SelectedMainQOutcome, SelectedMainQSearchResult},
        source_frame_writer::SelectedSourceFrameCandidate,
    },
    joc::emdf::metadata_owner::{MetadataEofProposal, MetadataSourceProposal},
    meter::prepared_job_identity::PreparedJobInputIdentity,
    publication::OutputSourceIdentity,
    timeline::{
        ClockError, CodecSourceIndex, FrontendCallbackIndex, PublicationDisposition,
        PublishedAuIndex, publication_for_source,
    },
};
pub use plan_admission::MEMORY_DESTINATION_SCHEME;
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub use jocforge_domain::publication::OutputConfiguration;
pub use jocforge_domain::transaction::{
    AttemptId, CallbackTransactionId, GtcOwnerReceipt, GtcOwnerReceiptError, ProgrammeId,
};

pub use jocforge_domain::publication::{
    OutputDurableAppendReceipt, OutputFinalExposureReceipt, OutputFinalizeProposal,
    OutputFinalizedProposal, OutputOwner, OutputOwnerError, OutputOwnerStateReference,
    OutputSourceAfterProposal, OutputSourceCommitReceipt, OutputSourceProposal,
};

/// Exact output-policy provider projection for one resolved selected carriage.
///
/// This value is not a validated encoding plan or publication authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedOutputProviderProjection {
    profile: ResolvedEncodingProfile,
    provider: OutputProvider,
}

impl SelectedOutputProviderProjection {
    fn project_selected_f15_output_provider(
        profile: ResolvedEncodingProfile,
    ) -> Result<Self, OutputRootBindingError> {
        let canonical_template = match profile.carriage() {
            EmdfCarriageProfile::DeployedCompat => DEPLOYED_COMPAT_PROVIDER_CANONICAL_UTF8,
            EmdfCarriageProfile::EtsiEmdf => ETSI_EMDF_PROVIDER_CANONICAL_UTF8,
            EmdfCarriageProfile::Unsupported => {
                return Err(OutputRootBindingError::UnsupportedProfile);
            }
        };
        let (frame_bytes, encoding_profile_id) =
            if profile.joc_reconstruction_layout().uses_seven_carriers() {
                let target = Flat7xI0D0TargetPlan::for_d0_rate(profile.codec_rate())
                    .ok_or(OutputRootBindingError::UnsupportedProfile)?;
                let bit_rate_kbps = target
                    .aggregate_rate_kbps()
                    .ok_or(OutputRootBindingError::UnsupportedProfile)?;
                (
                    target.aggregate_frame_bytes(),
                    format!(
                        "flat7x-i0-640-d0-{}-48k-{bit_rate_kbps}k",
                        bit_rate_kbps - 640
                    ),
                )
            } else {
                let frame_bytes = profile
                    .codec_rate()
                    .frame_bytes()
                    .ok_or(OutputRootBindingError::UnsupportedProfile)?;
                let frame_bytes = u32::try_from(frame_bytes)
                    .map_err(|_| OutputRootBindingError::UnsupportedProfile)?;
                let bit_rate_kbps = profile
                    .codec_rate()
                    .kbps()
                    .ok_or(OutputRootBindingError::UnsupportedProfile)?;
                (
                    frame_bytes,
                    format!("eac3-joc-48k-{bit_rate_kbps}k-acmod7-uncoupled-nonspx"),
                )
            };
        let projected_canonical_utf8 = canonical_template
            .replace("{encoding_profile_id}", &encoding_profile_id)
            .replace("{frame_bytes}", &frame_bytes.to_string());
        let provider_sha256 = Sha256::digest(projected_canonical_utf8.as_bytes()).into();
        Ok(Self {
            profile,
            provider: OutputProvider {
                profile_id: "selected-keyless-output-policy.v1".to_owned(),
                provider_sha256,
                frame_bytes,
                suppressed_sources: 2,
                staging_name_template: "attempt-{attempt_id}.ec3.partial".to_owned(),
                intent_name_template: "attempt-{attempt_id}.finalize-intent.json".to_owned(),
            },
        })
    }

    pub const fn profile(&self) -> ResolvedEncodingProfile {
        self.profile
    }

    pub const fn output_provider(&self) -> &OutputProvider {
        &self.provider
    }
}

const DEPLOYED_COMPAT_PROVIDER_CANONICAL_UTF8: &str = "{\"emdf_carriage_mode\":\"deployed_compat\",\"encoding_profile_id\":\"{encoding_profile_id}\",\"f15_dependency_manifest_sha256\":\"a2cf06839d3da81d14240ccd6526eebc0b878721d48a03fd0d0813f26961f6ce\",\"frame_bytes\":{frame_bytes},\"intent_name_template\":\"attempt-{attempt_id}.finalize-intent.json\",\"profile_id\":\"selected-keyless-output-policy.v1\",\"schema\":\"output-owner-provider.v1\",\"staging_name_template\":\"attempt-{attempt_id}.ec3.partial\",\"suppressed_sources\":2}";

const ETSI_EMDF_PROVIDER_CANONICAL_UTF8: &str = "{\"emdf_carriage_mode\":\"etsi_emdf\",\"encoding_profile_id\":\"{encoding_profile_id}\",\"f15_dependency_manifest_sha256\":\"a2cf06839d3da81d14240ccd6526eebc0b878721d48a03fd0d0813f26961f6ce\",\"frame_bytes\":{frame_bytes},\"intent_name_template\":\"attempt-{attempt_id}.finalize-intent.json\",\"profile_id\":\"selected-keyless-output-policy.v1\",\"schema\":\"output-owner-provider.v1\",\"staging_name_template\":\"attempt-{attempt_id}.ec3.partial\",\"suppressed_sources\":2}";

// This private plan boundary accepts only owner-validated provider values and parent preflight.
mod plan_admission;
pub use plan_admission::StreamSourcePlan;

use super::PreparedJobInput;
use crate::flat7x_pair_output::Flat7xPcmPairF15Candidate;

/// Retains the four typed owner values and pre-I/O destination capability for one encode request.
#[must_use]
pub struct AdmittedProductionPlan {
    inner: plan_admission::SelectedF15Plan,
}

/// Read-only source providers retained by the exact F15 admission for this input and profile.
///
/// The view cannot create or commit owner state. It lets source callbacks reuse the validated
/// BAP, JOC fit/retry, metadata, and keyless integrity values without loading a second provider
/// set outside the admitted plan.
#[derive(Clone, Copy)]
pub struct AdmittedSourceProviders<'a> {
    bap: &'a jocforge_domain::codec::bap::BapParameters,
    fit_score: &'a jocforge_domain::joc::fit_score::FitScoreProvider,
    representation_retry:
        &'a jocforge_domain::joc::coefficient_representation::RepresentationRetryProvider,
    metadata_owner: &'a jocforge_domain::joc::emdf::metadata_owner::ValidatedMetadataOwnerProvider,
    keyless_integrity: &'a jocforge_domain::integrity::keyless_checksum::KeylessIntegrityProvider,
}

impl<'a> AdmittedSourceProviders<'a> {
    pub const fn bap(&self) -> &'a jocforge_domain::codec::bap::BapParameters {
        self.bap
    }

    pub const fn fit_score(&self) -> &'a jocforge_domain::joc::fit_score::FitScoreProvider {
        self.fit_score
    }

    pub const fn representation_retry(
        &self,
    ) -> &'a jocforge_domain::joc::coefficient_representation::RepresentationRetryProvider {
        self.representation_retry
    }

    pub const fn metadata_owner(
        &self,
    ) -> &'a jocforge_domain::joc::emdf::metadata_owner::ValidatedMetadataOwnerProvider {
        self.metadata_owner
    }

    pub const fn keyless_integrity(
        &self,
    ) -> &'a jocforge_domain::integrity::keyless_checksum::KeylessIntegrityProvider {
        self.keyless_integrity
    }
}

impl AdmittedProductionPlan {
    /// Borrows the values validated and retained by this plan for source-stage composition.
    pub fn source_providers(&self) -> AdmittedSourceProviders<'_> {
        AdmittedSourceProviders {
            bap: self.inner.bap_parameters(),
            fit_score: self.inner.fit_score_provider(),
            representation_retry: self.inner.representation_retry_provider(),
            metadata_owner: self.inner.metadata_owner_provider(),
            keyless_integrity: self.inner.keyless_integrity_provider(),
        }
    }

    pub const fn output_binding(&self) -> &ProgrammeOutputBinding {
        self.inner.output_binding()
    }

    pub fn final_destination(&self) -> &str {
        self.inner.final_destination()
    }

    pub const fn resolved_profile(&self) -> ResolvedEncodingProfile {
        self.inner.resolved_profile()
    }

    pub fn staging_namespace(&self) -> &str {
        self.inner.staging_namespace()
    }

    pub fn is_bound_to(&self, input: &PreparedJobInput) -> bool {
        self.inner.is_bound_to(input)
    }

    /// Tests whether the plan retained this exact input admission and programme.
    pub fn is_bound_to_identity(
        &self,
        programme: &ProgrammeId,
        input: &Arc<PreparedJobInputIdentity>,
    ) -> bool {
        self.inner.is_bound_to_identity(programme, input)
    }
}

pub fn admit_selected_f15_plan(
    input: &PreparedJobInput,
    attempt_id: AttemptId,
    staging_owner_id: &OutputStagingOwnerId,
    final_destination: &str,
) -> Result<AdmittedProductionPlan, crate::EncodeError> {
    let inner = plan_admission::admit_selected_f15_plan(
        input,
        attempt_id,
        staging_owner_id,
        final_destination,
    )
    .map_err(|_| crate::EncodeError::F15AdmissionRejected)?;
    Ok(AdmittedProductionPlan { inner })
}

/// Admits the F15 output path for a CLI-selected reconstruction layout while retaining the
/// authored rate/carriage from PreparedJobInput.
pub fn admit_selected_f15_plan_for_profile(
    input: &PreparedJobInput,
    profile: ResolvedEncodingProfile,
    attempt_id: AttemptId,
    staging_owner_id: &OutputStagingOwnerId,
    final_destination: &str,
) -> Result<AdmittedProductionPlan, crate::EncodeError> {
    let inner = plan_admission::admit_selected_f15_plan_for_profile(
        input,
        profile,
        attempt_id,
        staging_owner_id,
        final_destination,
    )
    .map_err(|_| crate::EncodeError::F15AdmissionRejected)?;
    Ok(AdmittedProductionPlan { inner })
}

/// Admits the output plan for a complete fixed-layout PCM resource.
pub fn admit_pcm_f15_plan(
    programme: &ProgrammeId,
    input: &Arc<PreparedJobInputIdentity>,
    profile: ResolvedEncodingProfile,
    attempt_id: AttemptId,
    staging_owner_id: &OutputStagingOwnerId,
    final_destination: &str,
) -> Result<AdmittedProductionPlan, crate::EncodeError> {
    let inner = plan_admission::admit_pcm_f15_plan(
        programme,
        input,
        profile,
        attempt_id,
        staging_owner_id,
        final_destination,
    )
    .map_err(|_| crate::EncodeError::F15AdmissionRejected)?;
    Ok(AdmittedProductionPlan { inner })
}

/// Browser-target diagnostic: reports which F15 admission factor rejected a plan.
///
/// The typed admission error is flattened into `EncodeError::F15AdmissionRejected` for callers, so
/// a target without a log channel asks for the reason explicitly while the browser encode is
/// being brought up.
#[cfg(target_arch = "wasm32")]
pub fn admission_rejection_detail(
    input: &crate::PreparedJobInput,
    profile: ResolvedEncodingProfile,
    attempt_id: AttemptId,
    staging_owner_id: &OutputStagingOwnerId,
    final_destination: &str,
) -> Option<String> {
    plan_admission::admit_selected_f15_plan_for_profile(
        input,
        profile,
        attempt_id,
        staging_owner_id,
        final_destination,
    )
    .err()
    .map(|error| format!("{error:?}"))
}

#[cfg(test)]
mod tests;

/// Constructors exposed only to unit/integration tests for isolated IO checks.
///
/// This module is absent from default product builds. It is not an encoding-plan
/// validator and cannot be used as production authority.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use super::{
        OutputRootBindingError, OutputStagingOwnerId, ProgrammeOutputBinding,
        SelectedOutputProviderProjection,
    };
    use crate::PreparedJobInput;
    use jocforge_domain::transaction::AttemptId;

    /// Builds a synthetic binding for isolated staging tests only.
    pub fn bind_selected_output_for_test(
        input: &PreparedJobInput,
        attempt_id: AttemptId,
        staging_owner_id: OutputStagingOwnerId,
    ) -> Result<ProgrammeOutputBinding, OutputRootBindingError> {
        bind_output_for_profile_for_test(
            input,
            attempt_id,
            staging_owner_id,
            input.configuration().selected_profile(),
        )
    }
    /// Creates a test binding with the same projected provider as the selected layout.
    pub fn bind_output_for_profile_for_test(
        input: &PreparedJobInput,
        attempt_id: AttemptId,
        staging_owner_id: OutputStagingOwnerId,
        profile: super::ResolvedEncodingProfile,
    ) -> Result<ProgrammeOutputBinding, OutputRootBindingError> {
        let provider =
            SelectedOutputProviderProjection::project_selected_f15_output_provider(profile)?
                .output_provider()
                .clone();
        ProgrammeOutputBinding::for_test_from_prepared_input(
            input,
            attempt_id,
            staging_owner_id,
            provider,
        )
    }
}

/// Parent-owned opaque identity for one programme's output staging namespace.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct OutputStagingOwnerId(String);

impl OutputStagingOwnerId {
    /// Wraps a unique opaque identity supplied by the programme parent.
    ///
    /// The value is not derived from the attempt label, product name, or path.
    pub fn new(value: &str) -> Result<Self, OutputRootBindingError> {
        if value.is_empty() {
            return Err(OutputRootBindingError::EmptyStagingOwnerId);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Programme identity carried beside the existing F15 leaf state.
///
/// This is an output binding inside the programme parent, not a complete GTC
/// root or a commit coordinator. Its identifiers do not change F15 state bytes.
pub struct ProgrammeOutputBinding {
    programme_id: ProgrammeId,
    prepared_identity: Option<Arc<PreparedJobInputIdentity>>,
    attempt_id: AttemptId,
    staging_owner_id: OutputStagingOwnerId,
    output_owner: OutputOwner,
}

impl ProgrammeOutputBinding {
    /// Constructs a synthetic output binding from prepared input for tests only.
    ///
    /// This does not validate a complete encoding plan. Production construction
    /// remains unavailable until the trusted parent plan exists.
    #[cfg(any(test, feature = "test-support"))]
    fn for_test_from_prepared_input(
        input: &PreparedJobInput,
        attempt_id: AttemptId,
        staging_owner_id: OutputStagingOwnerId,
        provider: OutputProvider,
    ) -> Result<Self, OutputRootBindingError> {
        Self::for_test_values(
            input.programme_id().clone(),
            attempt_id,
            staging_owner_id,
            provider,
            input.configuration().output_reference().local_path(),
            input.configuration().source_samples(),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    fn for_test_values(
        programme_id: ProgrammeId,
        attempt_id: AttemptId,
        staging_owner_id: OutputStagingOwnerId,
        provider: OutputProvider,
        product_name: &str,
        source_samples: u64,
    ) -> Result<Self, OutputRootBindingError> {
        let attempt_label = canonical_attempt_label(attempt_id);
        let configuration =
            OutputConfiguration::new(provider, &attempt_label, product_name, source_samples)
                .map_err(OutputRootBindingError::OutputOwner)?;
        let output_owner = OutputOwner::cold(configuration);
        Self::bind_test_owner(programme_id, attempt_id, staging_owner_id, output_owner)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn bind_test_owner(
        programme_id: ProgrammeId,
        attempt_id: AttemptId,
        staging_owner_id: OutputStagingOwnerId,
        output_owner: OutputOwner,
    ) -> Result<Self, OutputRootBindingError> {
        if output_owner.configuration().attempt_id() != canonical_attempt_label(attempt_id) {
            return Err(OutputRootBindingError::AttemptBindingMismatch);
        }
        Ok(Self {
            programme_id,
            prepared_identity: None,
            attempt_id,
            staging_owner_id,
            output_owner,
        })
    }

    pub fn programme_id(&self) -> &ProgrammeId {
        &self.programme_id
    }

    pub const fn attempt_id(&self) -> AttemptId {
        self.attempt_id
    }

    pub fn staging_owner_id(&self) -> &OutputStagingOwnerId {
        &self.staging_owner_id
    }

    /// Reconstructs an isolated cold output root for the programme execution coordinator.
    ///
    /// This is available only before source zero. It carries the same admitted identifiers and
    /// configuration as the plan while giving the callback parent its own unique root value.
    pub fn fresh_cold_execution_binding(&self) -> Result<Self, OutputRootBindingError> {
        if self.output_owner.generation() != 0 || self.output_owner.next_source_index().value() != 0
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        let output_owner = OutputOwner::cold(self.output_owner.configuration().clone());
        if output_owner
            .state_digest()
            .map_err(OutputRootBindingError::OutputOwner)?
            != self
                .output_owner
                .state_digest()
                .map_err(OutputRootBindingError::OutputOwner)?
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        Ok(Self {
            programme_id: self.programme_id.clone(),
            prepared_identity: self.prepared_identity.clone(),
            attempt_id: self.attempt_id,
            staging_owner_id: self.staging_owner_id.clone(),
            output_owner,
        })
    }

    pub(super) fn output_owner(&self) -> &OutputOwner {
        &self.output_owner
    }

    /// Returns the next parent-owned output binding after one validated source proposal.
    ///
    /// The returned value is still a proposal for the enclosing twelve-owner replacement. The
    /// caller may use it to stage the next source only after the parent accepts this transition.
    pub fn with_after_source(
        self,
        after: OutputSourceAfterProposal,
    ) -> Result<Self, OutputRootBindingError> {
        let next_owner = after.into_after_owner();
        let expected_generation = self
            .output_owner
            .generation()
            .checked_add(1)
            .ok_or(OutputRootBindingError::GenerationOverflow)?;
        let expected_source = self
            .output_owner
            .next_source_index()
            .value()
            .checked_add(1)
            .ok_or(OutputRootBindingError::GenerationOverflow)?;
        if next_owner.configuration() != self.output_owner.configuration()
            || next_owner.generation() != expected_generation
            || next_owner.next_source_index().value() != expected_source
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        Ok(Self {
            programme_id: self.programme_id,
            prepared_identity: self.prepared_identity,
            attempt_id: self.attempt_id,
            staging_owner_id: self.staging_owner_id,
            output_owner: next_owner,
        })
    }

    /// Builds the Output owner receipt for one source proposal without installing its after-root.
    pub fn gtc_receipt_after_source(
        &self,
        after: &OutputSourceAfterProposal,
        transaction_id: CallbackTransactionId,
    ) -> Result<GtcOwnerReceipt, OutputRootBindingError> {
        let before_reference = self
            .output_owner
            .state_reference()
            .map_err(OutputRootBindingError::OutputOwner)?;
        let after_owner = after.after_owner();
        let expected_generation = before_reference
            .generation()
            .checked_add(1)
            .ok_or(OutputRootBindingError::GenerationOverflow)?;
        let expected_source = self
            .output_owner
            .next_source_index()
            .value()
            .checked_add(1)
            .ok_or(OutputRootBindingError::GenerationOverflow)?;
        if after_owner.configuration() != self.output_owner.configuration()
            || after_owner.generation() != expected_generation
            || after_owner.next_source_index().value() != expected_source
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        let after_reference = after_owner
            .state_reference()
            .map_err(OutputRootBindingError::OutputOwner)?;
        GtcOwnerReceipt::from_transition(
            before_reference
                .gtc_snapshot()
                .map_err(OutputRootBindingError::GtcReceipt)?,
            after_reference
                .gtc_snapshot()
                .map_err(OutputRootBindingError::GtcReceipt)?,
            transaction_id,
        )
        .map_err(OutputRootBindingError::GtcReceipt)
    }

    /// Returns the complete canonical output root for validation by its programme parent.
    ///
    /// The returned value is a read-only state reference. It grants no commit authority and does
    /// not replace the complete output owner held by this binding.
    pub fn gtc_state_reference(&self) -> Result<OutputOwnerStateReference, OutputRootBindingError> {
        self.output_owner
            .state_reference()
            .map_err(OutputRootBindingError::OutputOwner)
    }

    /// Projects the unchanged Output owner receipt for a priming MAIN callback.
    ///
    /// Callbacks zero and one do not advance the output source clock. This is valid only while
    /// the actual canonical output root is still cold; the parent remains responsible for
    /// installing it with the other callback owners.
    pub fn gtc_unchanged_callback_receipt(
        &self,
        callback_index: FrontendCallbackIndex,
        transaction_id: CallbackTransactionId,
    ) -> Result<GtcOwnerReceipt, OutputRootBindingError> {
        if callback_index.value() > 1 {
            return Err(OutputRootBindingError::PrimingCallbackOutOfRange);
        }
        let state = self.output_owner.state_json();
        if state.get("generation").and_then(serde_json::Value::as_u64) != Some(0)
            || state
                .get("next_source_index")
                .and_then(serde_json::Value::as_u64)
                != Some(0)
            || state
                .get("published_au_count")
                .and_then(serde_json::Value::as_u64)
                != Some(0)
            || state
                .get("durable_length")
                .and_then(serde_json::Value::as_u64)
                != Some(0)
            || state
                .get("ledger")
                .and_then(serde_json::Value::as_array)
                .is_none_or(|entries| !entries.is_empty())
            || state.get("finalized") != Some(&serde_json::Value::Bool(false))
            || state.get("final_product_sha256") != Some(&serde_json::Value::Null)
        {
            return Err(OutputRootBindingError::OutputRootNotCold);
        }
        let state_reference = self.gtc_state_reference()?;
        let snapshot = state_reference
            .gtc_snapshot()
            .map_err(OutputRootBindingError::GtcReceipt)?;
        GtcOwnerReceipt::from_transition(snapshot, snapshot, transaction_id)
            .map_err(OutputRootBindingError::GtcReceipt)
    }

    /// Installs a finalized output proposal only after its physical exposure receipt matches this
    /// binding's exact committed output root.
    ///
    /// Finalization preserves the output source clock, AU count, durable length and ledger. Its
    /// terminal evidence is the existing `OutputFinalExposureReceipt`; this method does not
    /// synthesize another GTC owner receipt.
    pub fn with_finalized(
        self,
        finalized: OutputFinalizedProposal,
    ) -> Result<Self, OutputRootBindingError> {
        let before_digest = self
            .output_owner
            .state_digest()
            .map_err(OutputRootBindingError::OutputOwner)?;
        if finalized.before_state_sha256() != &before_digest
            || finalized.after_owner().configuration() != self.output_owner.configuration()
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }

        let before = self.output_owner.state_json();
        let after = finalized.after_owner().state_json();
        for field in [
            "profile_id",
            "provider_sha256",
            "attempt_id",
            "staging_name",
            "generation",
            "next_source_index",
            "published_au_count",
            "durable_length",
            "ledger",
            "product_name",
        ] {
            if before.get(field) != after.get(field) {
                return Err(OutputRootBindingError::ProposalBindingMismatch);
            }
        }

        let receipt = finalized.receipt().as_json();
        if before.get("finalized") != Some(&serde_json::Value::Bool(false))
            || before.get("final_product_sha256") != Some(&serde_json::Value::Null)
            || after.get("finalized") != Some(&serde_json::Value::Bool(true))
            || receipt.get("attempt_id") != after.get("attempt_id")
            || receipt.get("product_length")
                != Some(&serde_json::Value::from(
                    self.output_configuration().expected_product_bytes(),
                ))
            || after.get("durable_length") != receipt.get("product_length")
            || after.get("final_product_sha256") != receipt.get("product_sha256")
            || receipt.get("atomic_replace") != Some(&serde_json::Value::Bool(true))
            || receipt.get("parent_fsync") != Some(&serde_json::Value::Bool(true))
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }

        let _after_reference = finalized
            .after_owner()
            .state_reference()
            .map_err(OutputRootBindingError::OutputOwner)?;
        let output_owner = finalized.into_after_owner();
        Ok(Self {
            programme_id: self.programme_id,
            prepared_identity: self.prepared_identity,
            attempt_id: self.attempt_id,
            staging_owner_id: self.staging_owner_id,
            output_owner,
        })
    }

    pub fn output_configuration(&self) -> &OutputConfiguration {
        self.output_owner.configuration()
    }

    /// Read-only source clock for the next admitted F15 proposal.
    pub const fn next_source_index(&self) -> CodecSourceIndex {
        self.output_owner.next_source_index()
    }

    pub fn validate_source_proposal(
        &self,
        bound: &ProgrammeOutputSourceProposal,
    ) -> Result<(), OutputRootBindingError> {
        self.validate_identity(
            bound.programme_id(),
            bound.attempt_id(),
            bound.staging_owner_id(),
        )?;
        let proposal = bound.proposal();
        let current_digest = self
            .output_owner
            .state_digest()
            .map_err(OutputRootBindingError::OutputOwner)?;
        let next_generation = self
            .output_owner
            .generation()
            .checked_add(1)
            .ok_or(OutputRootBindingError::GenerationOverflow)?;
        let identity = proposal.identity();
        let expected_dispatch = identity.source_index().value().checked_add(1);
        let expected_au = au_for_source(identity.source_index())
            .map_err(|_| OutputRootBindingError::ProposalBindingMismatch)?;
        if proposal.attempt_id() != canonical_attempt_label(self.attempt_id())
            || proposal.staging_name() != self.output_configuration().staging_name()
            || proposal.product_name() != self.output_configuration().product_name()
            || proposal.before_state_sha256() != &current_digest
            || proposal.proposed_generation() != next_generation
            || identity.source_index() != self.output_owner.next_source_index()
            || identity.dispatch().value() != expected_dispatch.unwrap_or(u64::MAX)
            || identity.au_index() != expected_au
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        Ok(())
    }

    pub fn validate_finalize_proposal(
        &self,
        bound: &ProgrammeOutputFinalizeProposal,
    ) -> Result<(), OutputRootBindingError> {
        self.validate_identity(
            bound.programme_id(),
            bound.attempt_id(),
            bound.staging_owner_id(),
        )?;
        let proposal = bound.proposal();
        let configuration = self.output_configuration();
        let current_digest = self
            .output_owner
            .state_digest()
            .map_err(OutputRootBindingError::OutputOwner)?;
        if proposal.attempt_id() != canonical_attempt_label(self.attempt_id())
            || proposal.staging_name() != configuration.staging_name()
            || proposal.product_name() != configuration.product_name()
            || proposal.state_sha256() != &current_digest
            || proposal.before_state_sha256() != &current_digest
            || proposal.before_generation() != self.output_owner.generation()
            || proposal.expected_length() != configuration.expected_product_bytes()
        {
            return Err(OutputRootBindingError::ProposalBindingMismatch);
        }
        Ok(())
    }

    fn validate_identity(
        &self,
        programme_id: &ProgrammeId,
        attempt_id: AttemptId,
        staging_owner_id: &OutputStagingOwnerId,
    ) -> Result<(), OutputRootBindingError> {
        if programme_id != self.programme_id() {
            return Err(OutputRootBindingError::ProgrammeIdentityMismatch);
        }
        if attempt_id != self.attempt_id() {
            return Err(OutputRootBindingError::AttemptIdentityMismatch);
        }
        if staging_owner_id != self.staging_owner_id() {
            return Err(OutputRootBindingError::StagingOwnerMismatch);
        }
        if self.output_configuration().attempt_id() != canonical_attempt_label(self.attempt_id()) {
            return Err(OutputRootBindingError::AttemptBindingMismatch);
        }
        Ok(())
    }

    fn bind_source_proposal(
        &self,
        proposal: OutputSourceProposal,
    ) -> Result<ProgrammeOutputSourceProposal, OutputRootBindingError> {
        let bound = ProgrammeOutputSourceProposal {
            programme_id: self.programme_id.clone(),
            attempt_id: self.attempt_id,
            staging_owner_id: self.staging_owner_id.clone(),
            proposal,
        };
        self.validate_source_proposal(&bound)?;
        Ok(bound)
    }

    fn bind_finalize_proposal(
        &self,
        proposal: OutputFinalizeProposal,
    ) -> Result<ProgrammeOutputFinalizeProposal, OutputRootBindingError> {
        let bound = ProgrammeOutputFinalizeProposal {
            programme_id: self.programme_id.clone(),
            attempt_id: self.attempt_id,
            staging_owner_id: self.staging_owner_id.clone(),
            proposal,
        };
        self.validate_finalize_proposal(&bound)?;
        Ok(bound)
    }

    fn validate_lineage(
        &self,
        programme_id: &ProgrammeId,
        attempt_id: AttemptId,
    ) -> Result<(), OutputPublicationPreparationError> {
        if programme_id != self.programme_id() {
            return Err(OutputPublicationPreparationError::ProgrammeIdentityMismatch);
        }
        if attempt_id != self.attempt_id() {
            return Err(OutputPublicationPreparationError::AttemptIdentityMismatch);
        }
        self.validate_output_attempt()
    }

    fn validate_output_attempt(&self) -> Result<(), OutputPublicationPreparationError> {
        if self.output_owner.configuration().attempt_id()
            != canonical_attempt_label(self.attempt_id())
        {
            return Err(OutputPublicationPreparationError::OutputAttemptBindingMismatch);
        }
        Ok(())
    }
}

/// F15 source proposal paired with its typed programme/output binding.
#[must_use]
#[derive(Debug)]
pub struct ProgrammeOutputSourceProposal {
    programme_id: ProgrammeId,
    attempt_id: AttemptId,
    staging_owner_id: OutputStagingOwnerId,
    proposal: OutputSourceProposal,
}

impl ProgrammeOutputSourceProposal {
    pub fn programme_id(&self) -> &ProgrammeId {
        &self.programme_id
    }

    pub const fn attempt_id(&self) -> AttemptId {
        self.attempt_id
    }

    pub fn staging_owner_id(&self) -> &OutputStagingOwnerId {
        &self.staging_owner_id
    }

    pub fn proposal(&self) -> &OutputSourceProposal {
        &self.proposal
    }

    pub fn into_proposal(self) -> OutputSourceProposal {
        self.proposal
    }
}

/// F15 finalize proposal paired with its typed programme/output binding.
#[must_use]
#[derive(Debug)]
pub struct ProgrammeOutputFinalizeProposal {
    programme_id: ProgrammeId,
    attempt_id: AttemptId,
    staging_owner_id: OutputStagingOwnerId,
    proposal: OutputFinalizeProposal,
}

impl ProgrammeOutputFinalizeProposal {
    pub fn programme_id(&self) -> &ProgrammeId {
        &self.programme_id
    }

    pub const fn attempt_id(&self) -> AttemptId {
        self.attempt_id
    }

    pub fn staging_owner_id(&self) -> &OutputStagingOwnerId {
        &self.staging_owner_id
    }

    pub fn proposal(&self) -> &OutputFinalizeProposal {
        &self.proposal
    }

    pub fn into_proposal(self) -> OutputFinalizeProposal {
        self.proposal
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputRootBindingError {
    UnsupportedProfile,
    EmptyStagingOwnerId,
    DestinationMismatch,
    AttemptBindingMismatch,
    PrimingCallbackOutOfRange,
    OutputRootNotCold,
    ProgrammeIdentityMismatch,
    AttemptIdentityMismatch,
    StagingOwnerMismatch,
    ProposalBindingMismatch,
    GenerationOverflow,
    GtcReceipt(GtcOwnerReceiptError),
    OutputOwner(OutputOwnerError),
}

impl std::fmt::Display for OutputRootBindingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedProfile => formatter.write_str("OUTPUT_PROFILE_UNSUPPORTED"),
            Self::EmptyStagingOwnerId => formatter.write_str("OUTPUT_STAGING_OWNER_ID"),
            Self::DestinationMismatch => formatter.write_str("OUTPUT_DESTINATION_MISMATCH"),
            Self::AttemptBindingMismatch => formatter.write_str("OUTPUT_ATTEMPT_BINDING"),
            Self::PrimingCallbackOutOfRange => {
                formatter.write_str("OUTPUT_PRIMING_CALLBACK_OUT_OF_RANGE")
            }
            Self::OutputRootNotCold => formatter.write_str("OUTPUT_ROOT_NOT_COLD"),
            Self::ProgrammeIdentityMismatch => {
                formatter.write_str("OUTPUT_PROGRAMME_IDENTITY_MISMATCH")
            }
            Self::AttemptIdentityMismatch => {
                formatter.write_str("OUTPUT_ATTEMPT_IDENTITY_MISMATCH")
            }
            Self::StagingOwnerMismatch => formatter.write_str("OUTPUT_STAGING_OWNER_MISMATCH"),
            Self::ProposalBindingMismatch => {
                formatter.write_str("OUTPUT_PROPOSAL_BINDING_MISMATCH")
            }
            Self::GenerationOverflow => formatter.write_str("OUTPUT_GENERATION_OVERFLOW"),
            Self::GtcReceipt(error) => write!(formatter, "OUTPUT_GTC_RECEIPT_{error:?}"),
            Self::OutputOwner(error) => write!(formatter, "{}", error.code()),
        }
    }
}

impl std::error::Error for OutputRootBindingError {}

fn canonical_attempt_label(attempt_id: AttemptId) -> String {
    attempt_id.value().to_string()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputPublicationPreparationError {
    NoBestFrame,
    FrameSourceMismatch,
    ProgrammeIdentityMismatch,
    AttemptIdentityMismatch,
    OutputAttemptBindingMismatch,
    OutputRootBinding(OutputRootBindingError),
    MetadataSourceMismatch,
    MetadataDispatchMismatch,
    MetadataAuMismatch,
    MetadataContainerDisposition,
    PreparedInputMismatch,
    CodecCandidateIntegrity,
    MetadataEofDisposition,
    OutputOwner(OutputOwnerError),
}

impl std::fmt::Display for OutputPublicationPreparationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBestFrame => formatter.write_str("OUTPUT_NO_BEST_FRAME"),
            Self::FrameSourceMismatch => formatter.write_str("OUTPUT_FRAME_SOURCE_MISMATCH"),
            Self::ProgrammeIdentityMismatch => {
                formatter.write_str("OUTPUT_PROGRAMME_IDENTITY_MISMATCH")
            }
            Self::AttemptIdentityMismatch => {
                formatter.write_str("OUTPUT_ATTEMPT_IDENTITY_MISMATCH")
            }
            Self::OutputAttemptBindingMismatch => {
                formatter.write_str("OUTPUT_ATTEMPT_BINDING_MISMATCH")
            }
            Self::OutputRootBinding(error) => write!(formatter, "{error}"),
            Self::MetadataSourceMismatch => formatter.write_str("OUTPUT_METADATA_SOURCE_MISMATCH"),
            Self::MetadataDispatchMismatch => {
                formatter.write_str("OUTPUT_METADATA_DISPATCH_MISMATCH")
            }
            Self::MetadataAuMismatch => formatter.write_str("OUTPUT_METADATA_AU_MISMATCH"),
            Self::MetadataContainerDisposition => {
                formatter.write_str("OUTPUT_METADATA_CONTAINER_DISPOSITION")
            }
            Self::PreparedInputMismatch => formatter.write_str("OUTPUT_PREPARED_INPUT_MISMATCH"),
            Self::CodecCandidateIntegrity => {
                formatter.write_str("OUTPUT_CODEC_CANDIDATE_INTEGRITY")
            }
            Self::MetadataEofDisposition => formatter.write_str("OUTPUT_METADATA_EOF_DISPOSITION"),
            Self::OutputOwner(error) => write!(formatter, "{}", error.code()),
        }
    }
}

impl std::error::Error for OutputPublicationPreparationError {}

/// Prepares the F15P source proposal from the already staged F13 owner result
/// and selected F12 q-search winner. It does not perform IO or install state.
pub fn prepare_output_source(
    output_root: &ProgrammeOutputBinding,
    metadata: &MetadataSourceProposal,
    q_search: &SelectedMainQSearchResult,
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    let SelectedMainQOutcome::Best(candidate) = q_search.outcome() else {
        return Err(OutputPublicationPreparationError::NoBestFrame);
    };
    prepare_output_source_for_frame(
        output_root,
        metadata,
        candidate.source_index(),
        candidate.frame_bytes(),
    )
}

/// Prepares an F15 source from the actual accepted F12 candidate and its retained same-source
/// receipts. It never reconstructs a q-search result or reruns F12.
pub fn prepare_output_source_from_candidate(
    prepared: &PreparedJobInput,
    output_root: &ProgrammeOutputBinding,
    metadata: &MetadataSourceProposal,
    candidate: &SelectedSourceFrameCandidate<'_>,
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    prepare_output_source_for_identity(
        output_root,
        prepared.programme_id(),
        &prepared.domain_identity_capability(),
        prepared.configuration().source_samples(),
        metadata,
        candidate,
    )
}

/// Stages a PCM source only against the exact resource admitted by this output plan.
pub fn prepare_pcm_output_source_from_candidate(
    output_root: &ProgrammeOutputBinding,
    programme: &ProgrammeId,
    input: &Arc<PreparedJobInputIdentity>,
    metadata: &MetadataSourceProposal,
    candidate: &SelectedSourceFrameCandidate<'_>,
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    let pcm = input
        .pcm_provenance()
        .ok_or(OutputPublicationPreparationError::PreparedInputMismatch)?;
    if !output_root
        .prepared_identity
        .as_ref()
        .is_some_and(|bound| Arc::ptr_eq(bound, input))
    {
        return Err(OutputPublicationPreparationError::PreparedInputMismatch);
    }
    prepare_output_source_for_identity(
        output_root,
        programme,
        input,
        pcm.source_samples(),
        metadata,
        candidate,
    )
}

fn prepare_output_source_for_identity(
    output_root: &ProgrammeOutputBinding,
    programme: &ProgrammeId,
    prepared_identity: &Arc<PreparedJobInputIdentity>,
    source_samples: u64,
    metadata: &MetadataSourceProposal,
    candidate: &SelectedSourceFrameCandidate<'_>,
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    if programme != output_root.programme_id()
        || source_samples != output_root.output_configuration().source_samples()
    {
        return Err(OutputPublicationPreparationError::PreparedInputMismatch);
    }
    validate_frame_for_input(programme, prepared_identity, metadata, candidate)?;
    let frame = candidate.frame();
    prepare_output_source_for_frame(
        output_root,
        metadata,
        frame.source_index(),
        frame.frame_bytes(),
    )
}

/// Checks the common source, metadata and frame evidence before either publication path.
pub(crate) fn validate_frame_for_input(
    programme: &ProgrammeId,
    prepared_identity: &Arc<PreparedJobInputIdentity>,
    metadata: &MetadataSourceProposal,
    candidate: &SelectedSourceFrameCandidate<'_>,
) -> Result<(), OutputPublicationPreparationError> {
    let numeric_plan = candidate.numeric_plan_receipt();
    let source_identity = numeric_plan.identity();
    let source_key = source_identity.source_stage_key();
    let frame = candidate.frame();
    let candidate_prepared_identity = source_key
        .prepared_job_input_identity()
        .ok_or(OutputPublicationPreparationError::PreparedInputMismatch)?;
    if !Arc::ptr_eq(candidate_prepared_identity, prepared_identity)
        || source_identity != frame.source_generation_identity()
        || candidate.bsi_input().source_identity() != source_identity
        || source_identity.source_index() != frame.source_index()
        || source_key.attempt_id() != metadata.bodies_lineage().attempt()
        || source_key.source_index() != metadata.bodies_lineage().source_index()
        || Some(source_key.transaction_id()) != metadata.consumer_transaction_id()
        || programme != metadata.bodies_lineage().programme_id()
    {
        return Err(OutputPublicationPreparationError::PreparedInputMismatch);
    }

    let expected_emdf = emdf_frame_input_for_source(
        metadata.parsed_container(),
        numeric_plan.shared_analysis(),
        programme,
        prepared_identity,
    )
    .map_err(|_| OutputPublicationPreparationError::MetadataContainerDisposition)?;
    if &expected_emdf != candidate.emdf_input() {
        return Err(OutputPublicationPreparationError::MetadataContainerDisposition);
    }

    let accepted_frame = AcceptedCodecFrame::from_candidate(frame)
        .map_err(|_| OutputPublicationPreparationError::CodecCandidateIntegrity)?;
    if accepted_frame != candidate.accepted_codec_frame()
        || !candidate.attempted_qs().contains(&frame.q())
    {
        return Err(OutputPublicationPreparationError::CodecCandidateIntegrity);
    }

    Ok(())
}

/// Prepares the generic OutputOwner transition from the validated Flat7x F15 pair candidate.
pub fn prepare_output_source_from_flat7x_pair(
    output_root: &ProgrammeOutputBinding,
    pair_candidate: &Flat7xPcmPairF15Candidate<'_>,
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    let pair = pair_candidate.append_proposal();
    let (i0_identity, d0_identity) = pair.source_identities();
    if i0_identity != d0_identity
        || i0_identity.programme_id != output_root.programme_id().as_str()
        || i0_identity.attempt != output_root.attempt_id().value()
        || pair.attempt_id() != output_root.output_configuration().attempt_id()
    {
        return Err(OutputPublicationPreparationError::PreparedInputMismatch);
    }
    let proposal = output_root
        .output_owner()
        .prepare_flat7x_pair_source(pair)
        .map_err(OutputPublicationPreparationError::OutputOwner)?;
    output_root
        .bind_source_proposal(proposal)
        .map_err(OutputPublicationPreparationError::OutputRootBinding)
}

/// Prepares the F15 source-clock transition for a Flat7x source that publishes no AU.
pub fn prepare_output_source_for_flat7x_suppressed(
    output_root: &ProgrammeOutputBinding,
    source_index: CodecSourceIndex,
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    let dispatch = source_index
        .dispatch()
        .map_err(|_| OutputPublicationPreparationError::MetadataDispatchMismatch)?;
    let identity = OutputSourceIdentity::new(source_index, dispatch, None);
    let proposal = output_root
        .output_owner()
        .prepare_flat7x_suppressed_source(identity)
        .map_err(OutputPublicationPreparationError::OutputOwner)?;
    output_root
        .bind_source_proposal(proposal)
        .map_err(OutputPublicationPreparationError::OutputRootBinding)
}

fn prepare_output_source_for_frame(
    output_root: &ProgrammeOutputBinding,
    metadata: &MetadataSourceProposal,
    source_index: CodecSourceIndex,
    frame: &[u8],
) -> Result<ProgrammeOutputSourceProposal, OutputPublicationPreparationError> {
    let lineage = metadata.bodies_lineage();
    output_root.validate_lineage(lineage.programme_id(), lineage.attempt())?;
    if source_index != lineage.source_index() {
        return Err(OutputPublicationPreparationError::FrameSourceMismatch);
    }
    let expected_dispatch = source_index
        .dispatch()
        .map_err(|_| OutputPublicationPreparationError::MetadataDispatchMismatch)?;
    if metadata.receipt().programme_id() != output_root.programme_id()
        || metadata.receipt().attempt() != output_root.attempt_id()
        || metadata.receipt().programme_id() != lineage.programme_id()
        || metadata.receipt().attempt() != lineage.attempt()
        || metadata.receipt().transaction_id() != lineage.transaction_id()
        || metadata.receipt().source_index() != source_index
    {
        return Err(OutputPublicationPreparationError::MetadataSourceMismatch);
    }
    if lineage.dispatch() != expected_dispatch || metadata.receipt().dispatch() != expected_dispatch
    {
        return Err(OutputPublicationPreparationError::MetadataDispatchMismatch);
    }

    let expected_au = au_for_source(source_index)
        .map_err(|_| OutputPublicationPreparationError::MetadataAuMismatch)?;
    if metadata.receipt().au_index() != expected_au {
        return Err(OutputPublicationPreparationError::MetadataAuMismatch);
    }
    if metadata.emdf().is_some() != expected_au.is_some() {
        return Err(OutputPublicationPreparationError::MetadataContainerDisposition);
    }

    let declared_frame_sha256: [u8; 32] = Sha256::digest(frame).into();
    let proposal = output_root
        .output_owner()
        .prepare_source(
            OutputSourceIdentity::new(source_index, expected_dispatch, expected_au),
            frame,
            &declared_frame_sha256,
        )
        .map_err(OutputPublicationPreparationError::OutputOwner)?;
    output_root
        .bind_source_proposal(proposal)
        .map_err(OutputPublicationPreparationError::OutputRootBinding)
}

fn au_for_source(source_index: CodecSourceIndex) -> Result<Option<PublishedAuIndex>, ClockError> {
    match publication_for_source(source_index)? {
        PublicationDisposition::Suppressed { .. } => Ok(None),
        PublicationDisposition::Published(consumption) => Ok(Some(consumption.au)),
    }
}

pub(crate) fn validate_eof_writer_dispositions(
    expected_sources: u64,
    metadata_eof: &MetadataEofProposal,
) -> Result<(), OutputPublicationPreparationError> {
    let ordinary_tail = expected_sources
        .checked_sub(1)
        .ok_or(OutputPublicationPreparationError::MetadataEofDisposition)?;
    let au_count = expected_sources
        .checked_sub(2)
        .ok_or(OutputPublicationPreparationError::MetadataEofDisposition)?;
    let mut expected_pending = Vec::with_capacity(7);
    for queue_id in [1_u8, 2, 11] {
        expected_pending.push((queue_id, CodecSourceIndex::new(au_count), "DROP_AT_DONE"));
        expected_pending.push((
            queue_id,
            CodecSourceIndex::new(ordinary_tail),
            "DROP_AT_DONE",
        ));
    }
    expected_pending.push((14, CodecSourceIndex::new(ordinary_tail), "DROP_AT_DONE"));
    let mut actual_pending = metadata_eof.pending_writer_dispositions();
    expected_pending
        .sort_by_key(|(queue_id, writer, disposition)| (*queue_id, writer.value(), *disposition));
    actual_pending
        .sort_by_key(|(queue_id, writer, disposition)| (*queue_id, writer.value(), *disposition));
    if metadata_eof.expected_sources() != expected_sources
        || !metadata_eof.after_is_finalized()
        || !metadata_eof.queues_are_empty()
        || !metadata_eof.pending_writers_are_drop_at_done()
        || actual_pending != expected_pending
    {
        return Err(OutputPublicationPreparationError::MetadataEofDisposition);
    }
    Ok(())
}

/// Binds metadata EOF's exact pending-writer disposition to the runtime output
/// plan before creating a terminal F15P proposal. No queue is popped or flushed.
pub fn prepare_output_finalize(
    output_root: &ProgrammeOutputBinding,
    metadata_eof: &MetadataEofProposal,
) -> Result<ProgrammeOutputFinalizeProposal, OutputPublicationPreparationError> {
    output_root.validate_lineage(metadata_eof.programme_id(), metadata_eof.attempt())?;
    let output_owner = output_root.output_owner();
    let expected_sources = output_owner.configuration().expected_sources();
    validate_eof_writer_dispositions(expected_sources, metadata_eof)?;
    let proposal = output_owner
        .prepare_finalize()
        .map_err(OutputPublicationPreparationError::OutputOwner)?;
    output_root
        .bind_finalize_proposal(proposal)
        .map_err(OutputPublicationPreparationError::OutputRootBinding)
}
