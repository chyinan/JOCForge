// pattern: Functional Core
//! Prepares selected inputs, coordinates owners and admits encoding plans for the pipeline.

pub use jocforge_domain::frontend::job_configuration::FileRenderTiming;
use jocforge_domain::frontend::job_configuration::{
    JobConfigurationError, PrimaryControlBindingError, PrimaryMetadataChunkHashes,
    SelectedJobConfiguration, SelectedPrimaryControlBinding, SelectedPrimaryRuntimeIdentity,
    bind_admitted_selected_input, bind_reconstructed_5_1_selected_input,
    parse_selected_job_configuration,
};
pub use jocforge_domain::frontend::job_configuration::{
    JobXmlIngressError, SelectedJobFileReferences, SelectedWaveDescriptor,
    parse_selected_job_file_references,
};
use jocforge_domain::frontend::{
    F01EProviderError, FrontendControlError, FrontendControlMachine, FrontendControlState,
    ValidatedF01EColdProvider,
    adm_file_storage_map::{
        AdmFileStorageChannelMap, AdmFileStorageMapError, build_adm_file_storage_channel_map,
    },
    adm_object_events::AdmittedSelectedObjectEvents,
    dbmd_sections::{
        DbmdSectionError, SelectedDbmdSections, parse_selected_dbmd_sections,
        reconstructed_5_1_control_defaults,
    },
    normal_control_snapshot::{
        NormalControlAdmFreshZeroReceipt, NormalControlAdmInputAfterState,
        NormalControlAdmInputContinuationProposal, NormalControlAdmInputProposal,
        NormalControlAdmInputSnapshot, NormalControlPreparedSnapshot, NormalControlSnapshotError,
        propose_next_normal_control_adm_input,
    },
    primary_metadata_control::{
        PrimaryMetadataControlError, PrimaryMetadataControlRows,
        produce_primary_metadata_control_rows,
    },
    selected_adm_graph::{
        SelectedAdmGraph, SelectedAdmGraphError, parse_reconstructed_5_1_adm_graph,
        parse_selected_adm_graph_for_pcm,
    },
};
pub use jocforge_domain::join_dsp_tasks;
use jocforge_domain::meter::prepared_job_identity::{
    NormalizedJobConfigurationIdentity, PreparedAdmChunkSpan,
    PreparedAdmGraphProvenance as DomainAdmGraphProvenance, PreparedInputResourceIdentity,
    PreparedJobInputIdentity, PreparedJobInputIdentityError,
};
pub use jocforge_domain::programme_metadata::{
    DeclaredMetadataError, DeclaredProgrammeMetadata, ProgrammeMetadataOrigin,
};
use jocforge_domain::spatial::{
    installed48_source_map::build_meter_installed48_source_map,
    selected_p11_geometry::SelectedP11Geometry,
    source_geometry_outer::{
        GlobalSourceGeometryError, GlobalSourceGeometrySnapshot,
        build_global_source_geometry_snapshot_from_adm_input,
    },
};
pub use jocforge_domain::state::EncodeError;
pub use jocforge_domain::timeline::SourceTimeRangeError;
use jocforge_domain::timeline::{AdmSampleCount, ClockError, FrontendCallbackIndex};
pub use jocforge_domain::transaction::ProgrammeId;
use jocforge_domain::transaction::{AttemptId, CallbackLineageIdentity};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;

mod worker;

pub mod channel_pcm_source;
pub mod channel_stream_output;
pub mod codec_source_bridge;
pub mod drc_source_bridge;
pub mod flat7x_pair_integrity;
pub mod flat7x_pair_output;
pub mod flat7x_pair_source;
pub mod independent_meter_callback;
pub mod integrity_source_bridge;
pub mod metadata_source_bridge;
pub mod meter_finalization_bridge;
pub mod meter_source_admission;
pub mod meter_source_bridge;
pub mod output_publication;
pub mod reader_eof_callback;
pub mod source_analysis_bridge;
pub mod source_frame_bridge;
pub mod spatial_callback;

/// LOCAL_TRANSLATION: immutable caller-resource binding after the input adapter
/// validates RIFF and supplies its descriptor and sample extent. This value is
/// input preparation only; it grants no metering, READY or encode authority.
#[derive(Debug)]
pub struct PreparedJobInput {
    programme_id: ProgrammeId,
    configuration: SelectedJobConfiguration,
    graph: PreparedAdmGraph,
    dbmd: SelectedDbmdSections,
    admitted_object_events: AdmittedSelectedObjectEvents,
    identity_envelope: Value,
    job_xml_sha256: [u8; 32],
    job_xml_bytes: u64,
    config_sha256: [u8; 32],
    resource_identity: ResourceIdentity,
    domain_identity: Arc<PreparedJobInputIdentity>,
    primary_control_binding: Option<SelectedPrimaryControlBinding>,
    primary_metadata_controls: Option<PrimaryMetadataControlRows>,
}

/// Cold F01E owner paired with the exact immutable input admission that created it.
pub struct PreparedF01EColdOwner {
    machine: FrontendControlMachine,
    provider: ValidatedF01EColdProvider,
    prepared_identity: Arc<PreparedJobInputIdentity>,
}

impl PreparedF01EColdOwner {
    pub const fn machine(&self) -> &FrontendControlMachine {
        &self.machine
    }

    pub const fn provider(&self) -> &ValidatedF01EColdProvider {
        &self.provider
    }

    pub const fn committed(&self) -> &FrontendControlState {
        self.machine.committed()
    }

    pub const fn generation(&self) -> u64 {
        self.machine.generation()
    }

    pub const fn attempt_id(&self) -> AttemptId {
        self.machine.committed().attempt_id()
    }

    pub(crate) fn into_machine(self) -> FrontendControlMachine {
        self.machine
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceIdentity {
    input_sha256: [u8; 32],
    resource_bytes: u64,
}

impl ResourceIdentity {
    /// Builds the identity from resident bytes, for callers that still hold the whole resource.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            input_sha256: Sha256::digest(bytes).into(),
            resource_bytes: bytes.len() as u64,
        }
    }

    /// Builds the identity from a value the parse already computed.
    #[must_use]
    pub const fn new(input_sha256: [u8; 32], resource_bytes: u64) -> Self {
        Self {
            input_sha256,
            resource_bytes,
        }
    }

    pub const fn input_sha256(self) -> [u8; 32] {
        self.input_sha256
    }

    pub const fn resource_bytes(self) -> u64 {
        self.resource_bytes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceChunkSpan {
    chunk_id: [u8; 4],
    payload_offset: u64,
    payload_bytes: u64,
    payload_sha256: [u8; 32],
}

impl ResourceChunkSpan {
    pub const fn chunk_id(self) -> [u8; 4] {
        self.chunk_id
    }

    pub const fn payload_offset(self) -> u64 {
        self.payload_offset
    }

    pub const fn payload_bytes(self) -> u64 {
        self.payload_bytes
    }

    pub const fn payload_sha256(self) -> [u8; 32] {
        self.payload_sha256
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedAdmGraphProvenance {
    parent_resource: ResourceIdentity,
    axml: ResourceChunkSpan,
    chna: ResourceChunkSpan,
    dbmd: ResourceChunkSpan,
}

impl PreparedAdmGraphProvenance {
    pub const fn parent_resource(self) -> ResourceIdentity {
        self.parent_resource
    }

    pub const fn axml(self) -> ResourceChunkSpan {
        self.axml
    }

    pub const fn chna(self) -> ResourceChunkSpan {
        self.chna
    }

    pub const fn dbmd(self) -> ResourceChunkSpan {
        self.dbmd
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAdmGraph {
    graph: SelectedAdmGraph,
    provenance: PreparedAdmGraphProvenance,
}

impl PreparedAdmGraph {
    pub const fn graph(&self) -> &SelectedAdmGraph {
        &self.graph
    }

    pub const fn provenance(&self) -> PreparedAdmGraphProvenance {
        self.provenance
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAdmFileStorageMap {
    resource_identity: ResourceIdentity,
    axml: ResourceChunkSpan,
    chna: ResourceChunkSpan,
    channels: AdmFileStorageChannelMap,
}

impl PreparedAdmFileStorageMap {
    pub const fn resource_identity(&self) -> ResourceIdentity {
        self.resource_identity
    }

    pub const fn axml(&self) -> ResourceChunkSpan {
        self.axml
    }

    pub const fn chna(&self) -> ResourceChunkSpan {
        self.chna
    }

    pub const fn channels(&self) -> &AdmFileStorageChannelMap {
        &self.channels
    }
}

/// Embedded ADM payloads borrowed from the same immutable resource allocation.
#[derive(Clone, Copy, Debug)]
pub struct SelectedAdmResourcePayloads<'a> {
    axml: &'a [u8],
    axml_offset: u64,
    chna: &'a [u8],
    chna_offset: u64,
    dbmd: &'a [u8],
    dbmd_offset: u64,
}

impl<'a> SelectedAdmResourcePayloads<'a> {
    /// Builds the three metadata payloads together with the resource offset each was read from.
    ///
    /// The offset is what makes the binding check possible without requiring the payload to share
    /// one allocation with the resource: a streaming parse owns copies, but it still knows where
    /// they came from.
    pub const fn new(
        axml: &'a [u8],
        axml_offset: u64,
        chna: &'a [u8],
        chna_offset: u64,
        dbmd: &'a [u8],
        dbmd_offset: u64,
    ) -> Self {
        Self {
            axml,
            axml_offset,
            chna,
            chna_offset,
            dbmd,
            dbmd_offset,
        }
    }
}

impl PreparedJobInput {
    pub fn programme_id(&self) -> &ProgrammeId {
        &self.programme_id
    }

    pub const fn configuration(&self) -> &SelectedJobConfiguration {
        &self.configuration
    }

    pub const fn graph(&self) -> &PreparedAdmGraph {
        &self.graph
    }

    pub const fn dbmd(&self) -> &SelectedDbmdSections {
        &self.dbmd
    }

    pub const fn admitted_object_events(&self) -> &AdmittedSelectedObjectEvents {
        &self.admitted_object_events
    }

    /// Whole-resource identity: length and SHA-256. The bytes themselves are not retained, so a
    /// streamed parse costs no resident input.
    pub const fn resource_identity(&self) -> ResourceIdentity {
        self.resource_identity
    }

    /// Returns the one domain-owned identity projection derived during admission.
    pub fn domain_identity(&self) -> &PreparedJobInputIdentity {
        self.domain_identity.as_ref()
    }

    /// Clones the one admission-created identity capability without recomputing either hash.
    pub fn domain_identity_capability(&self) -> Arc<PreparedJobInputIdentity> {
        Arc::clone(&self.domain_identity)
    }

    pub const fn primary_control_binding(&self) -> Option<&SelectedPrimaryControlBinding> {
        self.primary_control_binding.as_ref()
    }

    pub const fn primary_metadata_controls(&self) -> Option<&PrimaryMetadataControlRows> {
        self.primary_metadata_controls.as_ref()
    }

    /// Adds the F01E primary-source binding after an IO adapter supplies the actual data extent.
    pub fn bind_primary_control_rows(
        mut self,
        data_bytes: u64,
    ) -> Result<Self, PreparedJobInputError> {
        let graph = self.graph.graph();
        let data_bytes = if graph.bed_mix_sources().is_empty() {
            data_bytes
        } else {
            let physical_channels = u64::from(graph.file_channel_count());
            let bytes_per_sample = u64::from(self.configuration.wave().pcm_bits() / 8);
            let physical_stride = physical_channels * bytes_per_sample;
            if data_bytes % physical_stride != 0 {
                return Err(PreparedJobInputError::WaveTrackCountMismatch);
            }
            (data_bytes / physical_stride)
                * u64::from(graph.receipt().physical_track_count())
                * bytes_per_sample
        };
        let identity = SelectedPrimaryRuntimeIdentity {
            source_file_bytes: self.resource_identity.resource_bytes(),
            data_bytes,
            metadata_hashes: PrimaryMetadataChunkHashes::new(
                *graph.receipt().axml_sha256(),
                *graph.receipt().chna_sha256(),
                *self.dbmd.payload_sha256(),
            ),
            resource_sha256: self.resource_identity.input_sha256(),
            config_sha256: self.config_sha256,
            job_xml_sha256: self.job_xml_sha256,
            job_xml_bytes: self.job_xml_bytes,
        };
        let binding = if graph.is_reconstructed_5_1() {
            bind_reconstructed_5_1_selected_input(
                &self.configuration,
                identity,
                graph.file_channel_count(),
            )
        } else {
            bind_admitted_selected_input(&self.configuration, identity)
        }
        .map_err(PreparedJobInputError::PrimaryControlBinding)?;
        let controls = produce_primary_metadata_control_rows(&binding, graph, &self.dbmd)
            .map_err(PreparedJobInputError::PrimaryMetadataControls)?;
        self.primary_control_binding = Some(binding);
        self.primary_metadata_controls = Some(controls);
        Ok(self)
    }

    /// Constructs the versioned F01E cold owner from this input's paired configuration and graph.
    ///
    /// This binds the cold projection to one immutable `PreparedJobInput` and its programme/attempt
    /// identity. It does not resize or stage the 38-row normal-control snapshot, execute a callback,
    /// or create a DDP frame-view descriptor.
    pub fn f01e_cold_owner(
        &self,
        provider: &ValidatedF01EColdProvider,
        attempt_id: AttemptId,
    ) -> Result<PreparedF01EColdOwner, PreparedJobInputError> {
        let projected = provider
            .for_admitted_adm_input(&self.configuration, self.graph.graph())
            .map_err(PreparedJobInputError::F01EProviderProjection)?;
        let machine = FrontendControlMachine::from_provider(
            projected.clone(),
            self.programme_id.clone(),
            attempt_id,
        )
        .map_err(PreparedJobInputError::F01EColdOwner)?;
        Ok(PreparedF01EColdOwner {
            machine,
            provider: projected,
            prepared_identity: Arc::clone(&self.domain_identity),
        })
    }

    fn validate_f01e_cold_owner(
        &self,
        owner: &PreparedF01EColdOwner,
    ) -> Result<(), PreparedJobInputError> {
        if !Arc::ptr_eq(&self.domain_identity, &owner.prepared_identity)
            || owner.committed().programme_id() != &self.programme_id
            || owner.committed().schema() != "F01E_ADM_INPUT_COLD_PROJECTION_V1"
            || owner.committed().normalized_config().channels()
                != u32::from(self.configuration.wave().channels())
            || owner.committed().normalized_config().source_samples()
                != self.configuration.source_samples()
        {
            return Err(PreparedJobInputError::PreparedIdentityMismatch);
        }
        Ok(())
    }

    /// Binds one dynamic normal-control input view to this prepared input and its F01E owner.
    pub fn normal_control_adm_input_snapshot(
        &self,
        owner: &PreparedF01EColdOwner,
    ) -> Result<Arc<NormalControlAdmInputSnapshot>, PreparedJobInputError> {
        self.validate_f01e_cold_owner(owner)?;
        let binding = self
            .primary_control_binding
            .as_ref()
            .ok_or(PreparedJobInputError::PrimaryControlBindingUnavailable)?;
        NormalControlAdmInputSnapshot::from_admitted_adm_input(
            owner.committed(),
            owner.generation(),
            binding,
            self.graph.graph(),
            &self.admitted_object_events,
            &self.dbmd,
            Arc::clone(&self.domain_identity),
        )
        .map(Arc::new)
        .map_err(PreparedJobInputError::NormalControlSnapshot)
    }

    /// Proposes the first per-input NORMAL callback without installing owner after-state.
    pub fn propose_f01e_adm_normal_callback(
        &self,
        owner: &PreparedF01EColdOwner,
    ) -> Result<NormalControlAdmInputProposal, PreparedJobInputError> {
        let snapshot = self.normal_control_adm_input_snapshot(owner)?;
        let transaction_id = CallbackLineageIdentity::new(
            self.programme_id.clone(),
            owner.attempt_id(),
            owner.committed().callback_index(),
        );
        snapshot
            .propose_first_normal_callback(owner.committed(), owner.generation(), transaction_id)
            .map_err(PreparedJobInputError::NormalControlSnapshot)
    }

    /// Proposes the next selected 36/38-row NORMAL callback from the previous typed after-state.
    ///
    /// This binds the same prepared input and callback clock to a Meter source frame. The
    /// returned value is a borrowed, noncommitting continuation proposal; it has no canonical
    /// digest, parent installation, or GTC receipt authority.
    pub fn propose_f01e_adm_normal_continuation<'a>(
        &self,
        prepared_normal_input: &NormalControlAdmInputSnapshot,
        before: &'a NormalControlAdmInputAfterState,
        source_view: &meter_source_bridge::MeterSourceCallbackView<'_>,
    ) -> Result<NormalControlAdmInputContinuationProposal<'a>, PreparedJobInputError> {
        if !Arc::ptr_eq(
            &self.domain_identity,
            prepared_normal_input.prepared_input_identity(),
        ) || !Arc::ptr_eq(&self.domain_identity, before.prepared_input_identity())
            || prepared_normal_input.identity_sha256() != before.prepared_input_identity_sha256()
            || prepared_normal_input.programme_id() != self.programme_id()
            || prepared_normal_input.attempt_id() != before.attempt_id()
        {
            return Err(PreparedJobInputError::PreparedIdentityMismatch);
        }
        let transaction_id = CallbackLineageIdentity::new(
            self.programme_id.clone(),
            before.attempt_id(),
            before.next_callback_index(),
        );
        let proposal =
            propose_next_normal_control_adm_input(before, prepared_normal_input, transaction_id)
                .map_err(PreparedJobInputError::NormalControlSnapshot)?;
        let callback_value = proposal.transaction_id().callback_index().value();
        let callback_u64 = u64::from(callback_value);
        if !std::ptr::eq(self.graph.graph(), source_view.selected_graph())
            || source_view.physical_row_map().resource_identity() != self.resource_identity
            || source_view.physical_row_map().axml_sha256()
                != self.graph.graph().receipt().axml_sha256()
            || source_view.physical_row_map().chna_sha256()
                != self.graph.graph().receipt().chna_sha256()
            || source_view.physical_row_map().dbmd_sha256() != self.dbmd.payload_sha256()
            || source_view.source_identity().sha256() != self.resource_identity.input_sha256()
            || source_view.source_samples().value() != self.configuration.source_samples()
            || source_view.normal_callbacks().value()
                != proposal.after_state().expected_normal_callback_count()
            || source_view.phase() != meter_source_bridge::MeterCallbackPhase::NormalSource
            || source_view.callback_index().value() != callback_u64
            || source_view.source_cursor_before().value() != proposal.query_sample()
            || source_view.host_input_count().value() != u64::from(proposal.actual_samples())
            || source_view
                .source_cursor_before()
                .value()
                .checked_add(u64::from(proposal.actual_samples()))
                != Some(source_view.source_cursor_after().value())
            || source_view.source_read_index_before().value() != callback_u64
            || callback_u64.checked_add(1) != Some(source_view.source_read_index_after().value())
            || source_view.physical_rows().len()
                != usize::from(self.configuration.wave().channels())
            || before.input_physical_rows().value() != self.configuration.wave().channels()
        {
            return Err(PreparedJobInputError::NormalCallbackContinuityMismatch);
        }
        Ok(proposal)
    }

    /// Binds one dynamic F01E proposal and Meter source frame to the same input before
    /// projecting N+10 primary source geometry. This value stage cannot install either owner.
    pub fn propose_f01e_adm_normal_source_geometry(
        &self,
        owner: &PreparedF01EColdOwner,
        proposal: &NormalControlAdmInputProposal,
        source_view: &meter_source_bridge::MeterSourceCallbackView<'_>,
        geometry: &SelectedP11Geometry,
    ) -> Result<GlobalSourceGeometrySnapshot, PreparedJobInputError> {
        self.validate_f01e_cold_owner(owner)?;
        let normal_input = self.normal_control_adm_input_snapshot(owner)?;
        let transaction_id = proposal.transaction_id();
        let after = proposal.after_state();
        let callback_value = transaction_id.callback_index().value();
        let callback_u64 = u64::from(callback_value);
        if !Arc::ptr_eq(&self.domain_identity, after.prepared_input_identity())
            || proposal.before_generation() != owner.generation()
            || proposal.before_digest() != owner.committed().digest()
            || transaction_id.programme_id() != self.programme_id()
            || transaction_id.attempt_id() != owner.attempt_id()
            || callback_value != owner.committed().callback_index().value()
            || callback_value != 0
            || after.prepared_input_identity_sha256() != normal_input.identity_sha256()
            || after.processed_normal_callbacks().value() != 1
            || !std::ptr::eq(source_view.selected_graph(), self.graph.graph())
            || source_view.physical_row_map().resource_identity() != self.resource_identity
            || source_view.physical_row_map().axml_sha256()
                != self.graph.graph().receipt().axml_sha256()
            || source_view.physical_row_map().chna_sha256()
                != self.graph.graph().receipt().chna_sha256()
            || source_view.physical_row_map().dbmd_sha256() != self.dbmd.payload_sha256()
            || source_view.source_identity().sha256() != self.resource_identity.input_sha256()
            || source_view.source_samples().value() != self.configuration.source_samples()
            || source_view.normal_callbacks().value() != after.expected_normal_callback_count()
            || source_view.phase() != meter_source_bridge::MeterCallbackPhase::NormalSource
            || source_view.callback_index().value() != callback_u64
            || source_view.source_cursor_before().value() != proposal.query_sample()
            || source_view.host_input_count().value() != u64::from(proposal.actual_samples())
            || source_view
                .source_cursor_before()
                .value()
                .checked_add(u64::from(proposal.actual_samples()))
                != Some(source_view.source_cursor_after().value())
            || source_view.source_read_index_before().value() != callback_u64
            || callback_u64.checked_add(1) != Some(source_view.source_read_index_after().value())
            || source_view.physical_rows().len()
                != usize::from(self.configuration.wave().channels())
            || after.input_physical_rows().value() != self.configuration.wave().channels()
        {
            return Err(PreparedJobInputError::NormalSourceGeometryMismatch);
        }
        let controls = self
            .primary_metadata_controls
            .as_ref()
            .ok_or(PreparedJobInputError::PrimaryControlBindingUnavailable)?;
        let source_map = build_meter_installed48_source_map(controls, geometry)
            .map_err(|_| PreparedJobInputError::SourceMapProjection)?;
        build_global_source_geometry_snapshot_from_adm_input(
            self.graph.graph(),
            &source_map,
            proposal,
        )
        .map_err(PreparedJobInputError::SourceGeometry)
    }

    /// Binds one Meter zero-input frame to this prepared input and its completed normal proposal.
    pub fn bind_f01e_adm_fresh_zero_rows(
        &self,
        owner: &PreparedF01EColdOwner,
        proposal: &NormalControlAdmInputProposal,
        source_view: &meter_source_bridge::MeterSourceCallbackView<'_>,
    ) -> Result<NormalControlAdmFreshZeroReceipt, PreparedJobInputError> {
        self.validate_f01e_cold_owner(owner)?;
        let after = proposal.after_state();
        if !Arc::ptr_eq(&self.domain_identity, after.prepared_input_identity())
            || !Arc::ptr_eq(&self.domain_identity, &owner.prepared_identity)
            || proposal.before_generation() != owner.generation()
            || proposal.before_digest() != owner.committed().digest()
            || proposal.transaction_id().programme_id() != self.programme_id()
            || proposal.transaction_id().attempt_id() != owner.attempt_id()
            || proposal.transaction_id().callback_index() != owner.committed().callback_index()
            || !std::ptr::eq(self.graph.graph(), source_view.selected_graph())
            || source_view.source_identity().sha256() != self.resource_identity.input_sha256()
            || source_view.source_samples().value() != self.configuration.source_samples()
            || source_view.normal_callbacks().value() != after.expected_normal_callback_count()
            || source_view.phase() != meter_source_bridge::MeterCallbackPhase::ZeroInputDrain
            || source_view.source_cursor_before().value() != self.configuration.source_samples()
            || source_view.source_cursor_after().value() != self.configuration.source_samples()
            || source_view.source_read_index_before().value()
                != after.expected_normal_callback_count()
            || source_view.source_read_index_after().value()
                != after.expected_normal_callback_count()
            || source_view.host_input_count().value() != 0
            || source_view.source_padding_count().value() != 1_536
        {
            return Err(PreparedJobInputError::PreparedIdentityMismatch);
        }
        let callback_index = u32::try_from(source_view.callback_index().value()).map_err(|_| {
            PreparedJobInputError::NormalControlSnapshot(
                NormalControlSnapshotError::FreshZeroWindowMismatch,
            )
        })?;
        let delivery = CallbackLineageIdentity::new(
            self.programme_id.clone(),
            owner.attempt_id(),
            FrontendCallbackIndex::new(callback_index),
        );
        after
            .fresh_zero_view(delivery)
            .and_then(|view| view.validate_zero_physical_input_rows(source_view.physical_rows()))
            .map_err(PreparedJobInputError::NormalControlSnapshot)
    }

    /// Builds the reusable F01E callback snapshot from this admitted input and one cold owner.
    pub fn normal_control_prepared_snapshot(
        &self,
        state: &FrontendControlState,
    ) -> Result<Arc<NormalControlPreparedSnapshot>, PreparedJobInputError> {
        if state.programme_id() != &self.programme_id {
            return Err(PreparedJobInputError::ProgrammeIdentityMismatch);
        }
        let binding = self
            .primary_control_binding
            .as_ref()
            .ok_or(PreparedJobInputError::PrimaryControlBindingUnavailable)?;
        NormalControlPreparedSnapshot::from_validated(
            state,
            binding,
            self.graph.graph(),
            &self.admitted_object_events,
            &self.dbmd,
        )
        .map_err(PreparedJobInputError::NormalControlSnapshot)
    }

    pub const fn job_xml_sha256(&self) -> [u8; 32] {
        self.job_xml_sha256
    }

    pub const fn config_sha256(&self) -> [u8; 32] {
        self.config_sha256
    }

    pub const fn identity_envelope(&self) -> &Value {
        &self.identity_envelope
    }

    /// Exposes the converter-local channel map with the metadata's enclosing resource identity.
    ///
    /// This binds the map to this prepared AXML/CHNA resource; it does not bind map values to
    /// physical PCM rows or the downstream meter frame descriptor.
    pub fn converter_storage_map(
        &self,
    ) -> Result<PreparedAdmFileStorageMap, PreparedJobInputError> {
        let channels = build_adm_file_storage_channel_map(&self.graph.graph)
            .map_err(PreparedJobInputError::ConverterStorageMap)?;
        Ok(PreparedAdmFileStorageMap {
            resource_identity: self.resource_identity,
            axml: self.graph.provenance.axml,
            chna: self.graph.provenance.chna,
            channels,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparedJobInputError {
    RenderTimeline(jocforge_domain::timeline::SourceTimeRangeError),
    Configuration(JobConfigurationError),
    SampleCount(ClockError),
    GraphAdmission(SelectedAdmGraphError),
    GraphParse(SelectedAdmGraphError),
    ConverterStorageMap(AdmFileStorageMapError),
    DbmdParse(DbmdSectionError),
    MetadataPayloadBinding,
    WaveTrackCountMismatch,
    IdentityEnvelope,
    IdentityProjection(PreparedJobInputIdentityError),
    PrimaryControlBinding(PrimaryControlBindingError),
    PrimaryMetadataControls(PrimaryMetadataControlError),
    PrimaryControlBindingUnavailable,
    ProgrammeIdentityMismatch,
    PreparedIdentityMismatch,
    NormalSourceGeometryMismatch,
    NormalCallbackContinuityMismatch,
    SourceMapProjection,
    SourceGeometry(GlobalSourceGeometryError),
    F01EProviderProjection(F01EProviderError),
    F01EColdOwner(FrontendControlError),
    NormalControlSnapshot(NormalControlSnapshotError),
}

impl std::fmt::Display for PreparedJobInputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RenderTimeline(error) => write!(formatter, "invalid job render timeline: {error}"),
            Self::Configuration(error) => write!(formatter, "job configuration: {error:?}"),
            Self::SampleCount(error) => write!(formatter, "source sample count: {error:?}"),
            Self::GraphAdmission(error) => write!(formatter, "ADM graph admission: {error:?}"),
            Self::GraphParse(SelectedAdmGraphError::UidBitDepthMismatch { track_index, xml_bits, wave_bits }) => write!(formatter,
                "ADM physical track {track_index} declares XML bitDepth={xml_bits}, but WAVE PCM={wave_bits} bits. Re-export the ADM or correct the track UID bitDepth to match the stored PCM."),
            Self::GraphParse(SelectedAdmGraphError::ReconstructedFiveOne) => formatter.write_str("reconstructed ADM requires one ordered 5.1 bed followed by object tracks"),
            Self::GraphParse(error) => write!(formatter, "ADM graph parse: {error:?}"),
            Self::ConverterStorageMap(error) => {
                write!(formatter, "ADM converter storage map: {error:?}")
            }
            Self::DbmdParse(DbmdSectionError::ReconstructedMarker) => formatter.write_str("reconstructed ADM requires the six-byte OpenJOC DBMD marker, not authored or partial DBMD"),
            Self::DbmdParse(error) => write!(formatter, "DBMD parse: {error:?}"),
            Self::MetadataPayloadBinding => formatter.write_str(
                "ADM metadata payload is not a unique subslice of the selected resource",
            ),
            Self::WaveTrackCountMismatch => formatter.write_str(
                "RIFF PCM channel count does not match the admitted CHNA physical-track count",
            ),
            Self::IdentityEnvelope => {
                formatter.write_str("failed to serialize selected job identity envelope")
            }
            Self::IdentityProjection(error) => {
                write!(formatter, "prepared job identity projection: {error:?}")
            }
            Self::PrimaryControlBinding(error) => {
                write!(formatter, "primary control binding: {error:?}")
            }
            Self::PrimaryMetadataControls(error) => {
                write!(formatter, "primary metadata controls: {error:?}")
            }
            Self::PrimaryControlBindingUnavailable => {
                formatter.write_str("selected PCM extent is required before F01E callback staging")
            }
            Self::ProgrammeIdentityMismatch => {
                formatter.write_str("prepared input and F01E owner have different programme IDs")
            }
            Self::PreparedIdentityMismatch => formatter
                .write_str("F01E cold owner is bound to a different prepared input identity"),
            Self::NormalSourceGeometryMismatch => formatter.write_str(
                "dynamic F01E proposal and Meter normal source frame do not share one input and callback",
            ),
            Self::NormalCallbackContinuityMismatch => formatter.write_str(
                "dynamic F01E continuation and Meter normal source frame do not share one input and callback",
            ),
            Self::SourceMapProjection => {
                formatter.write_str("failed to build the admitted dynamic primary source map")
            }
            Self::SourceGeometry(error) => {
                write!(formatter, "dynamic primary source geometry: {error:?}")
            }
            Self::F01EProviderProjection(error) => {
                write!(formatter, "F01E dynamic cold projection: {error:?}")
            }
            Self::F01EColdOwner(error) => {
                write!(formatter, "F01E cold owner construction: {error:?}")
            }
            Self::NormalControlSnapshot(error) => {
                write!(
                    formatter,
                    "F01E normal-control prepared snapshot: {error:?}"
                )
            }
        }
    }
}

impl std::error::Error for PreparedJobInputError {}

/// Normalizes a selected job and binds embedded AXML/CHNA/DBMD views to one
/// caller-owned immutable resource. The input adapter must parse and validate
/// RIFF first, derive `wave`, `source_samples`, and payload views from that same
/// allocation, then pass them here. The caller supplies the opaque programme
/// identity separately; it is not derived from resource/config hashes. File
/// references in XML remain intent.
pub fn prepare_selected_job_input(
    programme_id: ProgrammeId,
    xml: &[u8],
    wave: SelectedWaveDescriptor,
    source_samples: u64,
    resource_identity: ResourceIdentity,
    metadata_payloads: SelectedAdmResourcePayloads<'_>,
) -> Result<PreparedJobInput, PreparedJobInputError> {
    prepare_adm_input(
        programme_id,
        xml,
        wave,
        source_samples,
        resource_identity,
        metadata_payloads,
        false,
    )
}

/// Opt-in alternative for the verified OpenJOC reconstructed input family.
/// The IO adapter must validate the original PCM and install the generated lanes.
pub fn prepare_reconstructed_5_1_job_input(
    programme_id: ProgrammeId,
    xml: &[u8],
    wave: SelectedWaveDescriptor,
    source_samples: u64,
    resource_identity: ResourceIdentity,
    metadata_payloads: SelectedAdmResourcePayloads<'_>,
) -> Result<PreparedJobInput, PreparedJobInputError> {
    if wave.sample_rate_hz() != 48_000 || wave.pcm_bits() != 24 {
        return Err(PreparedJobInputError::GraphParse(
            SelectedAdmGraphError::ReconstructedFiveOne,
        ));
    }
    prepare_adm_input(
        programme_id,
        xml,
        wave,
        source_samples,
        resource_identity,
        metadata_payloads,
        true,
    )
}

fn prepare_adm_input(
    programme_id: ProgrammeId,
    xml: &[u8],
    wave: SelectedWaveDescriptor,
    source_samples: u64,
    resource_identity: ResourceIdentity,
    metadata_payloads: SelectedAdmResourcePayloads<'_>,
    reconstructed_5_1: bool,
) -> Result<PreparedJobInput, PreparedJobInputError> {
    let axml_span = bind_resource_payload(
        *b"axml",
        metadata_payloads.axml,
        metadata_payloads.axml_offset,
    )?;
    let chna_span = bind_resource_payload(
        *b"chna",
        metadata_payloads.chna,
        metadata_payloads.chna_offset,
    )?;
    let dbmd_span = bind_resource_payload(
        *b"dbmd",
        metadata_payloads.dbmd,
        metadata_payloads.dbmd_offset,
    )?;
    let graph = if reconstructed_5_1 {
        parse_reconstructed_5_1_adm_graph(metadata_payloads.axml, metadata_payloads.chna)
    } else {
        parse_selected_adm_graph_for_pcm(
            metadata_payloads.axml,
            metadata_payloads.chna,
            wave.pcm_bits(),
        )
    }
    .map_err(PreparedJobInputError::GraphParse)?;
    let logical_channels = graph.receipt().physical_track_count();
    if wave.channels() != graph.file_channel_count() {
        return Err(PreparedJobInputError::WaveTrackCountMismatch);
    }
    let wave =
        SelectedWaveDescriptor::new(wave.sample_rate_hz(), logical_channels, wave.pcm_bits());
    let configuration = parse_selected_job_configuration(xml, wave, source_samples)
        .map_err(PreparedJobInputError::Configuration)?
        .resolve_render_timeline()
        .map_err(PreparedJobInputError::RenderTimeline)?;
    let graph = graph.with_render_timeline(configuration.render_timeline());
    if graph.receipt().axml_sha256() != &axml_span.payload_sha256()
        || graph.receipt().chna_sha256() != &chna_span.payload_sha256()
    {
        return Err(PreparedJobInputError::MetadataPayloadBinding);
    }
    let dbmd = if reconstructed_5_1 {
        reconstructed_5_1_control_defaults(metadata_payloads.dbmd, logical_channels)
            .map_err(PreparedJobInputError::DbmdParse)?
    } else {
        let mut dbmd = parse_selected_dbmd_sections(metadata_payloads.dbmd)
            .map_err(PreparedJobInputError::DbmdParse)?;
        dbmd.project_bed_mix(graph.bed_mix_sources())
            .map_err(PreparedJobInputError::DbmdParse)?;
        dbmd
    };
    let admitted_sample_count = AdmSampleCount::new(configuration.source_samples())
        .map_err(PreparedJobInputError::SampleCount)?;
    let admitted_object_events = graph
        .admit_object_events(admitted_sample_count)
        .map_err(PreparedJobInputError::GraphAdmission)?;
    let job_xml_sha256: [u8; 32] = Sha256::digest(xml).into();
    let mut identity_envelope = json!({
        "schema": "selected-job-config-identity.v1",
        "job_xml_sha256": hex_lower(&job_xml_sha256),
        "selected_input_label": configuration.input_kind().selected_label(),
        "normalized_f01e": configuration.normalized_identity_value()
    });
    if reconstructed_5_1 {
        identity_envelope["adm_ingress"] = json!("reconstructed-5.1-neutral-defaults-v1");
    }
    let identity_envelope = canonicalize_identity(identity_envelope);
    let identity_bytes = serde_json::to_vec(&identity_envelope)
        .map_err(|_| PreparedJobInputError::IdentityEnvelope)?;
    let config_sha256: [u8; 32] = Sha256::digest(identity_bytes).into();
    let job_xml_bytes = u64::try_from(xml.len()).map_err(|_| {
        PreparedJobInputError::PrimaryControlBinding(PrimaryControlBindingError::SourceExtent)
    })?;
    let graph = PreparedAdmGraph {
        graph,
        provenance: PreparedAdmGraphProvenance {
            parent_resource: resource_identity,
            axml: axml_span,
            chna: chna_span,
            dbmd: dbmd_span,
        },
    };
    let domain_resource = PreparedInputResourceIdentity::new(
        resource_identity.input_sha256(),
        resource_identity.resource_bytes(),
    );
    let graph_provenance = graph.provenance();
    let domain_graph = DomainAdmGraphProvenance::new(
        PreparedInputResourceIdentity::new(
            graph_provenance.parent_resource().input_sha256(),
            graph_provenance.parent_resource().resource_bytes(),
        ),
        PreparedAdmChunkSpan::new(
            graph_provenance.axml().chunk_id(),
            graph_provenance.axml().payload_offset(),
            graph_provenance.axml().payload_bytes(),
            graph_provenance.axml().payload_sha256(),
        ),
        PreparedAdmChunkSpan::new(
            graph_provenance.chna().chunk_id(),
            graph_provenance.chna().payload_offset(),
            graph_provenance.chna().payload_bytes(),
            graph_provenance.chna().payload_sha256(),
        ),
        PreparedAdmChunkSpan::new(
            graph_provenance.dbmd().chunk_id(),
            graph_provenance.dbmd().payload_offset(),
            graph_provenance.dbmd().payload_bytes(),
            graph_provenance.dbmd().payload_sha256(),
        ),
    );
    let domain_identity = PreparedJobInputIdentity::new(
        domain_resource,
        NormalizedJobConfigurationIdentity::new(
            config_sha256,
            job_xml_sha256,
            configuration.input_kind(),
        )
        .with_custom_dialnorm(configuration.custom_dialnorm()),
        domain_graph,
    )
    .map_err(PreparedJobInputError::IdentityProjection)?;
    Ok(PreparedJobInput {
        programme_id,
        configuration,
        graph,
        dbmd,
        admitted_object_events,
        identity_envelope,
        job_xml_sha256,
        job_xml_bytes,
        config_sha256,
        resource_identity,
        domain_identity: Arc::new(domain_identity),
        primary_control_binding: None,
        primary_metadata_controls: None,
    })
}

/// Builds the chunk span for one metadata payload the RIFF parse produced.
///
/// Provenance is now structural: the parser reads the payload, its offset and the whole-resource
/// SHA-256 from one reader, so a payload cannot come from a different resource without a different
/// hash. What remains here is span arithmetic — a payload that is empty or whose offset cannot
/// address an 8-byte chunk header is still rejected.
fn bind_resource_payload(
    chunk_id: [u8; 4],
    payload: &[u8],
    payload_offset: u64,
) -> Result<ResourceChunkSpan, PreparedJobInputError> {
    if payload.is_empty() {
        return Err(PreparedJobInputError::MetadataPayloadBinding);
    }
    let offset = usize::try_from(payload_offset)
        .map_err(|_| PreparedJobInputError::MetadataPayloadBinding)?;
    offset
        .checked_add(payload.len())
        .ok_or(PreparedJobInputError::MetadataPayloadBinding)?;
    offset
        .checked_sub(8)
        .ok_or(PreparedJobInputError::MetadataPayloadBinding)?;
    Ok(ResourceChunkSpan {
        chunk_id,
        payload_offset: u64::try_from(offset)
            .map_err(|_| PreparedJobInputError::MetadataPayloadBinding)?,
        payload_bytes: u64::try_from(payload.len())
            .map_err(|_| PreparedJobInputError::MetadataPayloadBinding)?,
        payload_sha256: Sha256::digest(payload).into(),
    })
}

fn canonicalize_identity(value: Value) -> Value {
    match value {
        Value::Object(object) => {
            let sorted: BTreeMap<_, _> = object.into_iter().collect();
            let mut canonical = Map::new();
            for (key, value) in sorted {
                canonical.insert(key, canonicalize_identity(value));
            }
            Value::Object(canonical)
        }
        Value::Array(values) => {
            Value::Array(values.into_iter().map(canonicalize_identity).collect())
        }
        scalar => scalar,
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

/// Admits one production plan for a prepared input and returns it ready for execution.
///
/// This is the product encode entry: it validates the embedded selected owner providers, the
/// caller's destination authority and the selected profile, then hands back the admitted plan.
/// Executing that plan is the pipeline's job — the encode stages need io adapters, which
/// application must not reach — so this entry fails closed on admission and never invents a
/// second, empty execution path.
pub fn encode(
    prepared: &PreparedJobInput,
    resolved_profile: jocforge_domain::profile::ResolvedEncodingProfile,
    attempt_id: jocforge_domain::transaction::AttemptId,
    staging_owner_id: &output_publication::OutputStagingOwnerId,
    final_destination: &str,
) -> Result<output_publication::AdmittedProductionPlan, EncodeError> {
    let plan = output_publication::admit_selected_f15_plan_for_profile(
        prepared,
        resolved_profile,
        attempt_id,
        staging_owner_id,
        final_destination,
    )?;
    if !plan.is_bound_to(prepared) {
        return Err(EncodeError::F15AdmissionRejected);
    }
    Ok(plan)
}
