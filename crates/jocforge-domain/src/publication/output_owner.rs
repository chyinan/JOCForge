// pattern: Functional Core
//! Noncommitting keyless output-owner proposals for the selected codec source clock.

use super::flat7x_au_output::{
    Flat7xAuAppendProposal, Flat7xAuAppendReceiptCandidate, Flat7xAuOutputLedgerEntry,
};
use crate::{
    codec::frame_size::Eac3FrameSize,
    integrity::crc16::eac3_crc16,
    profile::Flat7xI0D0TargetPlan,
    timeline::{CodecSourceIndex, JocDispatchIndex, PublishedAuIndex},
    transaction::{CanonicalStateBytes, GtcOwnerId, GtcOwnerReceiptError, GtcOwnerStateSnapshot},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const SUPPRESSED_SOURCES: u64 = 2;
const SOURCE_FRAME_SAMPLES: u64 = 1_536;
const OUTPUT_OWNER_ID: &str = "output";
const OUTPUT_STATE_REF: &str = "owners.output";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputOwnerError {
    ProviderJson,
    ProviderProfile,
    ProviderFrameSize,
    ProviderSuppressionCount,
    EmptyAttemptId,
    EmptyOutputName,
    OutputNameTooLong,
    EmptyProgramme,
    CountOverflow,
    SourceOrder,
    DispatchOrder,
    AuOrder,
    FrameLength,
    FrameHash,
    FrameCrc,
    StateEncoding,
    OutputOffset,
    OutputLedger,
    FinalizeLedger,
    DurableReceipt,
    FinalizeCounts,
    FinalizeReceipt,
}

impl OutputOwnerError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::ProviderJson => "OUTPUT_PROVIDER_JSON",
            Self::ProviderProfile => "OUTPUT_PROVIDER_PROFILE",
            Self::ProviderFrameSize => "OUTPUT_PROVIDER_FRAME_SIZE",
            Self::ProviderSuppressionCount => "OUTPUT_PROVIDER_SUPPRESSION_COUNT",
            Self::EmptyAttemptId => "OUTPUT_ATTEMPT_ID",
            Self::EmptyOutputName => "OUTPUT_NAME",
            Self::OutputNameTooLong => "OUTPUT_NAME_LENGTH",
            Self::EmptyProgramme => "OUTPUT_PROGRAMME_EMPTY",
            Self::CountOverflow => "OUTPUT_COUNT_OVERFLOW",
            Self::SourceOrder => "OUTPUT_SOURCE_CLOCK",
            Self::DispatchOrder => "OUTPUT_DISPATCH_CLOCK",
            Self::AuOrder => "OUTPUT_AU_CLOCK",
            Self::FrameLength => "OUTPUT_FRAME_LENGTH",
            Self::FrameHash => "OUTPUT_FRAME_HASH",
            Self::FrameCrc => "OUTPUT_FRAME_CRC",
            Self::StateEncoding => "OUTPUT_STATE_ENCODING",
            Self::OutputOffset => "OUTPUT_OFFSET",
            Self::OutputLedger => "OUTPUT_LEDGER",
            Self::FinalizeLedger => "OUTPUT_FINALIZE_LEDGER",
            Self::DurableReceipt => "OUTPUT_DURABLE_RECEIPT",
            Self::FinalizeCounts => "OUTPUT_FINALIZE_COUNTS",
            Self::FinalizeReceipt => "OUTPUT_FINALIZE_RECEIPT",
        }
    }
}

impl std::fmt::Display for OutputOwnerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for OutputOwnerError {}

/// Validated F15P profile and runtime extent. The primary 4,249/4,247 example
/// values are not read from the provider; counts derive from this programme's N.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputProvider {
    pub profile_id: String,
    pub provider_sha256: [u8; 32],
    pub frame_bytes: u32,
    pub suppressed_sources: u64,
    pub staging_name_template: String,
    pub intent_name_template: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputConfiguration {
    flat7x_target: Option<Flat7xI0D0TargetPlan>,
    profile_id: String,
    provider_sha256: [u8; 32],
    frame_bytes: u32,
    attempt_id: String,
    staging_name: String,
    intent_name: String,
    product_name: String,
    source_samples: u64,
    expected_sources: u64,
    expected_published_aus: u64,
    expected_product_bytes: u64,
}

impl OutputConfiguration {
    /// Builds the selected-profile configuration from an already admitted provider.
    /// Provider identity uses the provider's canonical JSON bytes; IO names remain
    /// caller-selected outputs of the approved F15P path policy.
    #[cfg(test)]
    pub fn from_provider_json(
        provider_bytes: &[u8],
        source_samples: u64,
        attempt_id: &str,
        product_name: &str,
    ) -> Result<Self, OutputOwnerError> {
        let provider: Value =
            serde_json::from_slice(provider_bytes).map_err(|_| OutputOwnerError::ProviderJson)?;
        if provider.get("schema").and_then(Value::as_str) != Some("output-owner-provider.v1") {
            return Err(OutputOwnerError::ProviderJson);
        }

        let profile_id = provider
            .get("profile_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or(OutputOwnerError::ProviderProfile)?
            .to_owned();
        let frame_bytes = provider
            .get("frame_bytes")
            .and_then(Value::as_u64)
            .ok_or(OutputOwnerError::ProviderFrameSize)?;
        let frame_bytes =
            u32::try_from(frame_bytes).map_err(|_| OutputOwnerError::ProviderFrameSize)?;
        if !is_supported_output_extent(frame_bytes) {
            return Err(OutputOwnerError::ProviderFrameSize);
        }
        let suppressed_sources = provider
            .get("suppressed_sources")
            .and_then(Value::as_u64)
            .ok_or(OutputOwnerError::ProviderSuppressionCount)?;
        if suppressed_sources != SUPPRESSED_SOURCES {
            return Err(OutputOwnerError::ProviderSuppressionCount);
        }

        let staging_template = provider
            .get("staging_name_template")
            .and_then(Value::as_str)
            .ok_or(OutputOwnerError::ProviderJson)?;
        let intent_template = provider
            .get("intent_name_template")
            .and_then(Value::as_str)
            .ok_or(OutputOwnerError::ProviderJson)?;
        Self::new(
            OutputProvider {
                profile_id,
                provider_sha256: sha256(
                    &serde_json::to_vec(&provider).map_err(|_| OutputOwnerError::ProviderJson)?,
                ),
                frame_bytes,
                suppressed_sources,
                staging_name_template: staging_template.to_owned(),
                intent_name_template: intent_template.to_owned(),
            },
            attempt_id,
            product_name,
            source_samples,
        )
    }

    pub fn new(
        provider: OutputProvider,
        attempt_id: &str,
        product_name: &str,
        source_samples: u64,
    ) -> Result<Self, OutputOwnerError> {
        let published_aus = source_samples.div_ceil(SOURCE_FRAME_SAMPLES);
        Self::with_published_aus(
            provider,
            attempt_id,
            product_name,
            source_samples,
            published_aus,
        )
    }

    /// Keeps the physical input extent and includes codec delay in the published AU budget.
    pub fn for_fixed_pcm(
        provider: OutputProvider,
        attempt_id: &str,
        product_name: &str,
        source_samples: u64,
    ) -> Result<Self, OutputOwnerError> {
        let timing = crate::timeline::PcmPresentationTiming::new(source_samples).map_err(
            |error| match error {
                crate::timeline::ClockError::ZeroSampleCount => OutputOwnerError::EmptyProgramme,
                crate::timeline::ClockError::ArithmeticOverflow => OutputOwnerError::CountOverflow,
            },
        )?;
        Self::with_published_aus(
            provider,
            attempt_id,
            product_name,
            source_samples,
            timing.published_aus(),
        )
    }

    fn with_published_aus(
        provider: OutputProvider,
        attempt_id: &str,
        product_name: &str,
        source_samples: u64,
        published_aus: u64,
    ) -> Result<Self, OutputOwnerError> {
        let profile_id = provider.profile_id;
        if profile_id.is_empty() {
            return Err(OutputOwnerError::ProviderProfile);
        }
        if !is_supported_output_extent(provider.frame_bytes) {
            return Err(OutputOwnerError::ProviderFrameSize);
        }
        if provider.suppressed_sources != SUPPRESSED_SOURCES {
            return Err(OutputOwnerError::ProviderSuppressionCount);
        }
        if attempt_id.is_empty() {
            return Err(OutputOwnerError::EmptyAttemptId);
        }
        let staging_name = provider
            .staging_name_template
            .replace("{attempt_id}", attempt_id);
        let intent_name = provider
            .intent_name_template
            .replace("{attempt_id}", attempt_id);
        if staging_name.is_empty() || intent_name.is_empty() || product_name.is_empty() {
            return Err(OutputOwnerError::EmptyOutputName);
        }
        if source_samples == 0 {
            return Err(OutputOwnerError::EmptyProgramme);
        }
        for value in [
            profile_id.as_str(),
            attempt_id,
            staging_name.as_str(),
            intent_name.as_str(),
            product_name,
        ] {
            if u16::try_from(value.len()).is_err() {
                return Err(OutputOwnerError::OutputNameTooLong);
            }
        }

        let expected_sources = published_aus
            .checked_add(SUPPRESSED_SOURCES)
            .ok_or(OutputOwnerError::CountOverflow)?;
        let expected_product_bytes = published_aus
            .checked_mul(u64::from(provider.frame_bytes))
            .ok_or(OutputOwnerError::CountOverflow)?;
        if published_aus > u64::from(u32::MAX) {
            return Err(OutputOwnerError::CountOverflow);
        }

        Ok(Self {
            profile_id,
            provider_sha256: provider.provider_sha256,
            // Legacy callers can identify pair-only extents by size; 4096 is also
            // a valid single-frame extent, so the production layout binds it explicitly.
            flat7x_target: if provider.frame_bytes > 4096 {
                Flat7xI0D0TargetPlan::from_au_bytes(provider.frame_bytes)
            } else {
                None
            },
            frame_bytes: provider.frame_bytes,
            attempt_id: attempt_id.to_owned(),
            staging_name: staging_name.clone(),
            intent_name: intent_name.clone(),
            product_name: product_name.to_owned(),
            source_samples,
            expected_sources,
            expected_published_aus: published_aus,
            expected_product_bytes,
        })
    }

    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }

    pub const fn provider_sha256(&self) -> &[u8; 32] {
        &self.provider_sha256
    }

    pub fn with_flat7x_target(
        mut self,
        target: Flat7xI0D0TargetPlan,
    ) -> Result<Self, OutputOwnerError> {
        if !target.is_supported() || self.frame_bytes != target.aggregate_frame_bytes() {
            return Err(OutputOwnerError::ProviderFrameSize);
        }
        self.flat7x_target = Some(target);
        Ok(self)
    }
    pub const fn flat7x_target(&self) -> Option<Flat7xI0D0TargetPlan> {
        self.flat7x_target
    }
    pub const fn frame_bytes(&self) -> u32 {
        self.frame_bytes
    }

    pub fn attempt_id(&self) -> &str {
        &self.attempt_id
    }

    pub fn staging_name(&self) -> &str {
        &self.staging_name
    }

    pub fn intent_name(&self) -> &str {
        &self.intent_name
    }

    pub fn product_name(&self) -> &str {
        &self.product_name
    }

    pub const fn source_samples(&self) -> u64 {
        self.source_samples
    }

    pub const fn expected_sources(&self) -> u64 {
        self.expected_sources
    }

    pub const fn expected_published_aus(&self) -> u64 {
        self.expected_published_aus
    }

    pub const fn expected_product_bytes(&self) -> u64 {
        self.expected_product_bytes
    }
}

fn is_supported_output_extent(frame_bytes: u32) -> bool {
    if Flat7xI0D0TargetPlan::from_au_bytes(frame_bytes).is_some() {
        return true;
    }
    usize::try_from(frame_bytes)
        .ok()
        .and_then(Eac3FrameSize::from_frame_bytes)
        .is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputSourceIdentity {
    source_index: CodecSourceIndex,
    dispatch: JocDispatchIndex,
    au_index: Option<PublishedAuIndex>,
}

impl OutputSourceIdentity {
    pub const fn new(
        source_index: CodecSourceIndex,
        dispatch: JocDispatchIndex,
        au_index: Option<PublishedAuIndex>,
    ) -> Self {
        Self {
            source_index,
            dispatch,
            au_index,
        }
    }

    pub const fn source_index(self) -> CodecSourceIndex {
        self.source_index
    }

    pub const fn dispatch(self) -> JocDispatchIndex {
        self.dispatch
    }

    pub const fn au_index(self) -> Option<PublishedAuIndex> {
        self.au_index
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LedgerEntry {
    au_index: PublishedAuIndex,
    offset: u64,
    length: u32,
    frame_sha256: [u8; 32],
    crc_residual: u16,
}

impl LedgerEntry {
    fn append_bytes(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.au_index.value().to_le_bytes());
        bytes.extend_from_slice(&self.offset.to_le_bytes());
        bytes.extend_from_slice(&self.length.to_le_bytes());
        bytes.extend_from_slice(&self.frame_sha256);
        bytes.extend_from_slice(&self.crc_residual.to_le_bytes());
    }

    fn as_json(&self) -> Value {
        json!({
            "au_index": self.au_index.value(),
            "offset": self.offset,
            "length": self.length,
            "frame_sha256": hex_lower(&self.frame_sha256),
            "crc_residual": self.crc_residual,
        })
    }
}

/// Completed pages are shared by the committed state and its single-AU proposals.
/// A rejected or competing proposal owns its tail and cannot modify an earlier snapshot.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct OutputLedger {
    pages: Arc<Vec<Arc<[LedgerEntry]>>>,
    // Each completed page is immutable. Share its wire bytes between proposals.
    encoded_pages: Arc<Vec<Arc<[u8]>>>,
    tail: Vec<LedgerEntry>,
    // Only native experimental pairs use a compact, versioned owner state.
    // The durable ledger itself always retains every entry.
    pair_root: Option<[u8; 32]>,
}

impl OutputLedger {
    const PAGE_ENTRIES: usize = 128;

    fn len(&self) -> usize {
        self.pages.len() * Self::PAGE_ENTRIES + self.tail.len()
    }

    fn iter(&self) -> impl Iterator<Item = &LedgerEntry> {
        self.pages
            .iter()
            .flat_map(|page| page.iter())
            .chain(&self.tail)
    }

    fn pair_ledger() -> Self {
        Self {
            pair_root: Some(sha256(b"Flat7xPairLedgerV1\0")),
            ..Self::default()
        }
    }

    fn extend_pair_root(previous: &[u8; 32], entry: &LedgerEntry) -> [u8; 32] {
        let mut bytes = Vec::with_capacity(86);
        bytes.extend_from_slice(previous);
        entry.append_bytes(&mut bytes);
        sha256(&bytes)
    }

    fn check_pair_root(&self) -> Result<(), OutputOwnerError> {
        if let Some(root) = self.pair_root {
            let replayed = self
                .iter()
                .fold(sha256(b"Flat7xPairLedgerV1\0"), |previous, entry| {
                    Self::extend_pair_root(&previous, entry)
                });
            if replayed != root {
                return Err(OutputOwnerError::FinalizeLedger);
            }
        }
        Ok(())
    }

    fn push(&mut self, entry: LedgerEntry) {
        if let Some(previous) = self.pair_root {
            self.pair_root = Some(Self::extend_pair_root(&previous, &entry));
        }
        self.tail.push(entry);
        if self.tail.len() == Self::PAGE_ENTRIES {
            let page = std::mem::take(&mut self.tail);
            if self.pair_root.is_none() {
                let mut encoded = Vec::with_capacity(Self::PAGE_ENTRIES * 54);
                for entry in &page {
                    entry.append_bytes(&mut encoded);
                }
                Arc::make_mut(&mut self.encoded_pages).push(Arc::from(encoded));
            }
            Arc::make_mut(&mut self.pages).push(Arc::from(page));
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct OutputState {
    profile_id: String,
    provider_sha256: [u8; 32],
    attempt_id: String,
    staging_name: String,
    generation: u64,
    next_source_index: CodecSourceIndex,
    published_au_count: u64,
    durable_length: u64,
    ledger: OutputLedger,
    finalized: bool,
    product_name: String,
    final_product_sha256: Option<[u8; 32]>,
}

impl OutputState {
    fn from_configuration(configuration: &OutputConfiguration) -> Self {
        Self {
            profile_id: configuration.profile_id.clone(),
            provider_sha256: configuration.provider_sha256,
            attempt_id: configuration.attempt_id.clone(),
            staging_name: configuration.staging_name.clone(),
            generation: 0,
            next_source_index: CodecSourceIndex::new(0),
            published_au_count: 0,
            durable_length: 0,
            ledger: if cfg!(not(target_arch = "wasm32")) && configuration.flat7x_target().is_some()
            {
                OutputLedger::pair_ledger()
            } else {
                OutputLedger::default()
            },
            finalized: false,
            product_name: configuration.product_name.clone(),
            final_product_sha256: None,
        }
    }

    fn as_json(&self) -> Value {
        json!({
            "profile_id": self.profile_id,
            "provider_sha256": hex_lower(&self.provider_sha256),
            "attempt_id": self.attempt_id,
            "staging_name": self.staging_name,
            "generation": self.generation,
            "next_source_index": self.next_source_index.value(),
            "published_au_count": self.published_au_count,
            "durable_length": self.durable_length,
            "ledger": self.ledger.iter().map(LedgerEntry::as_json).collect::<Vec<_>>(),
            "finalized": self.finalized,
            "product_name": self.product_name,
            "final_product_sha256": self.final_product_sha256.map(|sha| hex_lower(&sha)),
        })
    }

    fn header(&self) -> Result<Vec<u8>, OutputOwnerError> {
        let mut bytes = if self.ledger.pair_root.is_some() {
            b"Flat7xOutputStateV2\0".to_vec()
        } else {
            b"OutputStateV1\0".to_vec()
        };
        append_text(&mut bytes, &self.profile_id)?;
        append_text(&mut bytes, &self.attempt_id)?;
        append_text(&mut bytes, &self.staging_name)?;
        bytes.extend_from_slice(&self.provider_sha256);
        bytes.extend_from_slice(&self.generation.to_le_bytes());
        bytes.extend_from_slice(&self.next_source_index.value().to_le_bytes());
        bytes.extend_from_slice(&self.published_au_count.to_le_bytes());
        bytes.extend_from_slice(&self.durable_length.to_le_bytes());
        bytes.extend_from_slice(
            &u32::try_from(self.ledger.len())
                .map_err(|_| OutputOwnerError::StateEncoding)?
                .to_le_bytes(),
        );
        Ok(bytes)
    }

    fn append_tail(&self, bytes: &mut Vec<u8>) -> Result<(), OutputOwnerError> {
        for entry in &self.ledger.tail {
            entry.append_bytes(bytes);
        }
        self.append_final_fields(bytes)
    }

    fn append_final_fields(&self, bytes: &mut Vec<u8>) -> Result<(), OutputOwnerError> {
        bytes.push(u8::from(self.finalized));
        append_text(bytes, &self.product_name)?;
        match self.final_product_sha256 {
            Some(sha256) => {
                bytes.push(1);
                bytes.extend_from_slice(&sha256);
            }
            None => bytes.push(0),
        }
        Ok(())
    }

    fn canonical_bytes(&self) -> Result<Vec<u8>, OutputOwnerError> {
        let mut bytes = self.header()?;
        if let Some(root) = self.ledger.pair_root {
            bytes.extend_from_slice(&root);
            self.append_final_fields(&mut bytes)?;
            return Ok(bytes);
        }
        bytes.reserve(self.ledger.len() * 54);
        for page in self.ledger.encoded_pages.iter() {
            bytes.extend_from_slice(page);
        }
        self.append_tail(&mut bytes)?;
        Ok(bytes)
    }
}

#[must_use]
#[derive(Debug)]
pub struct OutputOwner {
    configuration: OutputConfiguration,
    state: OutputState,
    // The owner takes a finished snapshot. Only a separate proposal can change it.
    snapshot: std::sync::OnceLock<Arc<CanonicalStateBytes>>,
}

/// Read-only GTC reference over OutputStateV1 or the native Flat7xOutputStateV2.
///
/// This carries the owner's current canonical bytes and the instance-specific
/// cold digest. It creates neither a GTC OwnerReceipt nor a parent commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputOwnerStateReference {
    generation: u64,
    state_sha256: [u8; 32],
    cold_sha256: [u8; 32],
    canonical: Arc<CanonicalStateBytes>,
}

impl OutputOwnerStateReference {
    pub const fn owner_id(&self) -> &'static str {
        OUTPUT_OWNER_ID
    }

    pub const fn state_ref(&self) -> &'static str {
        OUTPUT_STATE_REF
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub const fn state_sha256(&self) -> &[u8; 32] {
        &self.state_sha256
    }

    pub const fn cold_sha256(&self) -> &[u8; 32] {
        &self.cold_sha256
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        self.canonical.bytes()
    }

    /// Adapts a complete OutputOwner state reference to the registered GTC state member.
    ///
    /// This view does not create a production output binding or grant install authority.
    pub fn gtc_snapshot(&self) -> Result<GtcOwnerStateSnapshot<'_>, GtcOwnerReceiptError> {
        self.canonical
            .snapshot(GtcOwnerId::Output, self.generation, self.cold_sha256)
    }
}

// The pair ledger already binds the exact immutable bytes to both source receipts.
#[derive(Clone, Copy)]
enum SourceIntegrity<'a> {
    Single(&'a [u8; 32]),
    Pair(&'a Flat7xAuOutputLedgerEntry),
}

impl OutputOwner {
    pub fn cold(configuration: OutputConfiguration) -> Self {
        let state = OutputState::from_configuration(&configuration);
        Self {
            configuration,
            state,
            snapshot: std::sync::OnceLock::default(),
        }
    }

    pub fn prepare_source(
        &self,
        identity: OutputSourceIdentity,
        frame: &[u8],
        declared_frame_sha256: &[u8; 32],
    ) -> Result<OutputSourceProposal, OutputOwnerError> {
        self.prepare_checked_source(
            identity,
            frame,
            SourceIntegrity::Single(declared_frame_sha256),
        )
    }

    /// Prepares one aggregate source from a receipt-validated Flat7x I0+D0 F15 proposal.
    ///
    /// The pair proposal carries separate I0 and D0 frame CRC residuals; the aggregate AU extent
    /// is validated against those typed frame lengths rather than as one E-AC-3 syncframe.
    pub fn prepare_flat7x_pair_source(
        &self,
        pair: &Flat7xAuAppendProposal<'_>,
    ) -> Result<OutputSourceProposal, OutputOwnerError> {
        let target = self
            .configuration
            .flat7x_target()
            .ok_or(OutputOwnerError::FrameLength)?;
        let (i0_identity, d0_identity) = pair.source_identities();
        let ledger = pair.ledger_entry();
        if pair.attempt_id() != self.configuration.attempt_id()
            || i0_identity != d0_identity
            || ledger.frame_lengths() != (target.i0().frame_bytes(), target.d0().frame_bytes())
            || ledger.frame_crc_residuals() != (0, 0)
            || ledger.length() != target.aggregate_frame_bytes()
            || u32::try_from(pair.bytes().len()).ok() != Some(target.aggregate_frame_bytes())
            || self.configuration.frame_bytes() != target.aggregate_frame_bytes()
        {
            return Err(OutputOwnerError::FrameLength);
        }
        if ledger.metadata_identity()
            != (
                i0_identity.source_index,
                i0_identity.dispatch,
                ledger.au_index(),
            )
            || i0_identity.au_index != Some(ledger.au_index())
        {
            return Err(OutputOwnerError::AuOrder);
        }
        let identity = OutputSourceIdentity::new(
            i0_identity.source_index,
            i0_identity.dispatch,
            i0_identity.au_index,
        );
        self.prepare_checked_source(identity, pair.bytes(), SourceIntegrity::Pair(ledger))
    }

    /// Advances the Flat7x output source clock for a suppressed source without a frame payload.
    pub fn prepare_flat7x_suppressed_source(
        &self,
        identity: OutputSourceIdentity,
    ) -> Result<OutputSourceProposal, OutputOwnerError> {
        let source = identity.source_index.value();
        if self.configuration.flat7x_target().is_none()
            || self.state.finalized
            || source >= SUPPRESSED_SOURCES
            || source != self.state.next_source_index.value()
        {
            return Err(OutputOwnerError::SourceOrder);
        }
        let expected_dispatch = source
            .checked_add(1)
            .ok_or(OutputOwnerError::DispatchOrder)?;
        if identity.dispatch.value() != expected_dispatch {
            return Err(OutputOwnerError::DispatchOrder);
        }
        if identity.au_index.is_some() {
            return Err(OutputOwnerError::AuOrder);
        }
        let before_state_sha256 = self.state_digest()?;
        let mut after_state = self.state.clone();
        after_state.generation = after_state
            .generation
            .checked_add(1)
            .ok_or(OutputOwnerError::CountOverflow)?;
        after_state.next_source_index = CodecSourceIndex::new(
            source
                .checked_add(1)
                .ok_or(OutputOwnerError::CountOverflow)?,
        );
        let canonical = Arc::new(CanonicalStateBytes::new(after_state.canonical_bytes()?));
        let after_state_sha256 = canonical.digest();
        Ok(OutputSourceProposal::Suppressed(
            OutputSuppressedSourceProposal {
                receipt: OutputSuppressedSourceReceipt {
                    source_index: identity.source_index,
                    dispatch: identity.dispatch,
                    before_sha256: before_state_sha256,
                    after_sha256: after_state_sha256,
                },
                after_owner: Self {
                    configuration: self.configuration.clone(),
                    state: after_state,
                    snapshot: std::sync::OnceLock::from(canonical),
                },
            },
        ))
    }

    fn prepare_checked_source(
        &self,
        identity: OutputSourceIdentity,
        frame: &[u8],
        integrity: SourceIntegrity<'_>,
    ) -> Result<OutputSourceProposal, OutputOwnerError> {
        let source = identity.source_index.value();
        if self.state.finalized
            || source != self.state.next_source_index.value()
            || source >= self.configuration.expected_sources
        {
            return Err(OutputOwnerError::SourceOrder);
        }
        let expected_dispatch = source
            .checked_add(1)
            .ok_or(OutputOwnerError::DispatchOrder)?;
        if identity.dispatch.value() != expected_dispatch {
            return Err(OutputOwnerError::DispatchOrder);
        }
        let expected_au = source
            .checked_sub(SUPPRESSED_SOURCES)
            .map(PublishedAuIndex::new);
        if identity.au_index != expected_au {
            return Err(OutputOwnerError::AuOrder);
        }
        if frame.len() != self.configuration.frame_bytes as usize {
            return Err(OutputOwnerError::FrameLength);
        }
        let frame_sha256 = match integrity {
            SourceIntegrity::Pair(ledger) => *ledger.au_sha256(),
            SourceIntegrity::Single(declared) => {
                let actual = sha256(frame);
                if &actual != declared {
                    return Err(OutputOwnerError::FrameHash);
                }
                if eac3_crc16(&frame[2..]) != 0 {
                    return Err(OutputOwnerError::FrameCrc);
                }
                actual
            }
        };
        let crc_residual = 0;

        let before_state_sha256 = self.state_digest()?;
        let mut after_state = self.state.clone();
        after_state.generation = after_state
            .generation
            .checked_add(1)
            .ok_or(OutputOwnerError::CountOverflow)?;
        after_state.next_source_index = CodecSourceIndex::new(
            source
                .checked_add(1)
                .ok_or(OutputOwnerError::CountOverflow)?,
        );

        if source < SUPPRESSED_SOURCES {
            let canonical = Arc::new(CanonicalStateBytes::new(after_state.canonical_bytes()?));
            let after_state_sha256 = canonical.digest();
            return Ok(OutputSourceProposal::Suppressed(
                OutputSuppressedSourceProposal {
                    receipt: OutputSuppressedSourceReceipt {
                        source_index: identity.source_index,
                        dispatch: identity.dispatch,
                        before_sha256: before_state_sha256,
                        after_sha256: after_state_sha256,
                    },
                    after_owner: Self {
                        configuration: self.configuration.clone(),
                        state: after_state,
                        snapshot: std::sync::OnceLock::from(canonical),
                    },
                },
            ));
        }

        let au_index = identity.au_index.ok_or(OutputOwnerError::AuOrder)?;
        let offset = au_index
            .value()
            .checked_mul(u64::from(self.configuration.frame_bytes))
            .ok_or(OutputOwnerError::OutputOffset)?;
        if offset != self.state.durable_length {
            return Err(OutputOwnerError::OutputOffset);
        }
        let entry = LedgerEntry {
            au_index,
            offset,
            length: self.configuration.frame_bytes,
            frame_sha256,
            crc_residual,
        };
        after_state.published_au_count = after_state
            .published_au_count
            .checked_add(1)
            .ok_or(OutputOwnerError::CountOverflow)?;
        after_state.durable_length = after_state
            .durable_length
            .checked_add(u64::from(self.configuration.frame_bytes))
            .ok_or(OutputOwnerError::CountOverflow)?;
        after_state.ledger.push(entry.clone());

        let canonical = Arc::new(CanonicalStateBytes::new(after_state.canonical_bytes()?));
        let proposed_after_sha256 = canonical.digest();
        let proposal = OutputAppendProposal {
            attempt_id: self.state.attempt_id.clone(),
            staging_name: self.state.staging_name.clone(),
            identity,
            expected_offset: offset,
            frame_bytes: frame.to_vec().into_boxed_slice(),
            frame_sha256,
            before_state_sha256,
            proposed_after_sha256,
            ledger_entry: entry,
            after_owner: Self {
                configuration: self.configuration.clone(),
                state: after_state,
                snapshot: std::sync::OnceLock::from(canonical),
            },
        };
        Ok(OutputSourceProposal::Append(proposal))
    }

    pub fn prepare_finalize(&self) -> Result<OutputFinalizeProposal, OutputOwnerError> {
        if self.state.finalized
            || self.state.next_source_index.value() != self.configuration.expected_sources
            || self.state.published_au_count != self.configuration.expected_published_aus
            || u64::try_from(self.state.ledger.len())
                .map_err(|_| OutputOwnerError::FinalizeCounts)?
                != self.configuration.expected_published_aus
            || self.state.durable_length != self.configuration.expected_product_bytes
        {
            return Err(OutputOwnerError::FinalizeCounts);
        }
        for (index, entry) in self.state.ledger.iter().enumerate() {
            let au_index = u64::try_from(index).map_err(|_| OutputOwnerError::FinalizeLedger)?;
            let expected_offset = au_index
                .checked_mul(u64::from(self.configuration.frame_bytes))
                .ok_or(OutputOwnerError::FinalizeLedger)?;
            if entry.au_index.value() != au_index
                || entry.offset != expected_offset
                || entry.length != self.configuration.frame_bytes
                || entry.crc_residual != 0
            {
                return Err(OutputOwnerError::FinalizeLedger);
            }
        }
        self.state.ledger.check_pair_root()?;
        let ledger_sha256 = sha256(&ledger_preimage(&self.state.ledger)?);
        Ok(OutputFinalizeProposal {
            attempt_id: self.state.attempt_id.clone(),
            staging_name: self.state.staging_name.clone(),
            product_name: self.state.product_name.clone(),
            state_sha256: self.state_digest()?,
            expected_length: self.state.durable_length,
            ledger_sha256,
            before_state_sha256: self.state_digest()?,
            configuration: self.configuration.clone(),
            before_state: self.state.clone(),
        })
    }

    pub fn state_json(&self) -> Value {
        self.state.as_json()
    }

    pub fn state_sha256(&self) -> Result<String, OutputOwnerError> {
        Ok(hex_lower(&self.state_digest()?))
    }

    /// Read-only GTC parent preflight values; they do not grant state mutation.
    pub const fn generation(&self) -> u64 {
        self.state.generation
    }

    pub const fn next_source_index(&self) -> CodecSourceIndex {
        self.state.next_source_index
    }

    fn canonical_snapshot(&self) -> Result<&Arc<CanonicalStateBytes>, OutputOwnerError> {
        if let Some(snapshot) = self.snapshot.get() {
            return Ok(snapshot);
        }
        let snapshot = Arc::new(CanonicalStateBytes::new(self.state.canonical_bytes()?));
        Ok(self.snapshot.get_or_init(|| snapshot))
    }

    pub fn state_digest(&self) -> Result<[u8; 32], OutputOwnerError> {
        Ok(self.canonical_snapshot()?.digest())
    }

    /// Returns the complete immutable owner state under the approved GTC member key.
    pub fn state_reference(&self) -> Result<OutputOwnerStateReference, OutputOwnerError> {
        let canonical = Arc::clone(self.canonical_snapshot()?);
        let cold_state = OutputState::from_configuration(&self.configuration);
        let cold_bytes = cold_state.canonical_bytes()?;
        Ok(OutputOwnerStateReference {
            generation: self.state.generation,
            state_sha256: canonical.digest(),
            cold_sha256: sha256(&cold_bytes),
            canonical,
        })
    }

    pub fn configuration(&self) -> &OutputConfiguration {
        &self.configuration
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputSuppressedSourceReceipt {
    source_index: CodecSourceIndex,
    dispatch: JocDispatchIndex,
    before_sha256: [u8; 32],
    after_sha256: [u8; 32],
}

impl OutputSuppressedSourceReceipt {
    pub const fn source_index(self) -> CodecSourceIndex {
        self.source_index
    }

    pub const fn dispatch(self) -> JocDispatchIndex {
        self.dispatch
    }

    pub const fn before_sha256(&self) -> &[u8; 32] {
        &self.before_sha256
    }

    pub const fn after_sha256(&self) -> &[u8; 32] {
        &self.after_sha256
    }

    pub fn as_json(self) -> Value {
        json!({
            "schema": "output-suppressed-source-receipt.v1",
            "owner_id": "output",
            "source_index": self.source_index.value(),
            "dispatch": self.dispatch.value(),
            "au_index": null,
            "before_sha256": hex_lower(&self.before_sha256),
            "after_sha256": hex_lower(&self.after_sha256),
            "append_required": false,
            "commit_count": 1,
        })
    }
}

#[must_use]
#[derive(Debug)]
pub struct OutputSuppressedSourceProposal {
    receipt: OutputSuppressedSourceReceipt,
    after_owner: OutputOwner,
}

impl OutputSuppressedSourceProposal {
    pub const fn receipt(&self) -> OutputSuppressedSourceReceipt {
        self.receipt
    }

    pub fn attempt_id(&self) -> &str {
        self.after_owner.configuration.attempt_id()
    }

    pub fn staging_name(&self) -> &str {
        self.after_owner.configuration.staging_name()
    }

    pub fn product_name(&self) -> &str {
        self.after_owner.configuration.product_name()
    }

    pub const fn proposed_generation(&self) -> u64 {
        self.after_owner.state.generation
    }

    pub fn into_after(self) -> OutputSourceAfterProposal {
        let receipt = OutputSourceCommitReceipt::Suppressed(self.receipt);
        OutputSourceAfterProposal {
            receipt,
            durable_append_receipt: None,
            after_owner: self.after_owner,
        }
    }
}

#[must_use]
#[derive(Debug)]
pub enum OutputSourceProposal {
    Suppressed(OutputSuppressedSourceProposal),
    Append(OutputAppendProposal),
}

impl OutputSourceProposal {
    pub fn attempt_id(&self) -> &str {
        match self {
            Self::Suppressed(proposal) => proposal.attempt_id(),
            Self::Append(proposal) => proposal.attempt_id(),
        }
    }

    pub fn staging_name(&self) -> &str {
        match self {
            Self::Suppressed(proposal) => proposal.staging_name(),
            Self::Append(proposal) => proposal.staging_name(),
        }
    }

    pub fn product_name(&self) -> &str {
        match self {
            Self::Suppressed(proposal) => proposal.product_name(),
            Self::Append(proposal) => proposal.after_owner.configuration.product_name(),
        }
    }

    pub const fn identity(&self) -> OutputSourceIdentity {
        match self {
            Self::Suppressed(proposal) => OutputSourceIdentity::new(
                proposal.receipt.source_index,
                proposal.receipt.dispatch,
                None,
            ),
            Self::Append(proposal) => proposal.identity,
        }
    }

    pub const fn before_state_sha256(&self) -> &[u8; 32] {
        match self {
            Self::Suppressed(proposal) => proposal.receipt.before_sha256(),
            Self::Append(proposal) => proposal.before_state_sha256(),
        }
    }

    pub const fn proposed_generation(&self) -> u64 {
        match self {
            Self::Suppressed(proposal) => proposal.proposed_generation(),
            Self::Append(proposal) => proposal.after_owner.state.generation,
        }
    }
}

#[must_use]
#[derive(Debug)]
pub struct OutputAppendProposal {
    attempt_id: String,
    staging_name: String,
    identity: OutputSourceIdentity,
    expected_offset: u64,
    frame_bytes: Box<[u8]>,
    frame_sha256: [u8; 32],
    before_state_sha256: [u8; 32],
    proposed_after_sha256: [u8; 32],
    ledger_entry: LedgerEntry,
    after_owner: OutputOwner,
}

impl OutputAppendProposal {
    pub fn as_json(&self) -> Value {
        json!({
            "schema": "output-append-proposal.v1",
            "attempt_id": self.attempt_id,
            "staging_name": self.staging_name,
            "source_index": self.identity.source_index.value(),
            "dispatch": self.identity.dispatch.value(),
            "au_index": self.identity.au_index.map(PublishedAuIndex::value),
            "expected_offset": self.expected_offset,
            "frame_bytes": self.frame_bytes.len(),
            "frame_sha256": hex_lower(&self.frame_sha256),
            "frame_hex": hex_lower(&self.frame_bytes),
            "before_state_sha256": hex_lower(&self.before_state_sha256),
            "proposed_after_sha256": hex_lower(&self.proposed_after_sha256),
            "ledger_entry": self.ledger_entry.as_json(),
        })
    }

    pub fn frame_bytes(&self) -> &[u8] {
        &self.frame_bytes
    }

    pub const fn identity(&self) -> OutputSourceIdentity {
        self.identity
    }

    pub const fn expected_offset(&self) -> u64 {
        self.expected_offset
    }

    pub fn attempt_id(&self) -> &str {
        &self.attempt_id
    }

    pub fn staging_name(&self) -> &str {
        &self.staging_name
    }

    pub const fn frame_sha256(&self) -> &[u8; 32] {
        &self.frame_sha256
    }

    pub const fn before_state_sha256(&self) -> &[u8; 32] {
        &self.before_state_sha256
    }

    pub const fn proposed_after_sha256(&self) -> &[u8; 32] {
        &self.proposed_after_sha256
    }

    pub fn proposal_sha256(&self) -> Result<[u8; 32], OutputOwnerError> {
        let bytes =
            serde_json::to_vec(&self.as_json()).map_err(|_| OutputOwnerError::StateEncoding)?;
        Ok(sha256(&bytes))
    }

    /// Constructs the typed receipt after the trusted IO shell reports successful durability.
    /// This does not perform filesystem operations.
    ///
    /// # Safety
    ///
    /// The caller must have consumed this exact proposal through the trusted IO shell and
    /// completed its full append protocol: write exactly this proposal's frame size at its
    /// expected offset using the configured attempt and staging file; verify the resulting
    /// length; read back bytes identical to `self.frame_bytes` and verify their SHA-256; verify
    /// CRC residual zero; flush the file; and successfully call the platform file durability
    /// operation. `write_calls`, `readback_sha256`, and `crc_residual` must be the observations
    /// from that operation, not caller-asserted values. Calling this without those completed IO
    /// facts would create false durable evidence and violate the publication contract.
    #[allow(unsafe_code)]
    pub unsafe fn record_durable_io_success(
        &self,
        write_calls: Vec<u64>,
        readback_sha256: [u8; 32],
        crc_residual: u16,
    ) -> Result<OutputDurableAppendReceipt, OutputOwnerError> {
        self.build_durable_append_receipt(write_calls, readback_sha256, crc_residual)
    }

    /// Records a trusted pair-aware IO receipt against this aggregate OutputOwner proposal.
    ///
    /// The pair adapter verifies I0 and D0 frame CRCs independently; this method maps their
    /// successful pair result onto the OutputOwner's aggregate append receipt.
    ///
    /// # Safety
    ///
    /// The caller must pass the receipt returned by the trusted Flat7x AU IO adapter after it
    /// has written these exact proposal bytes, synced the file, verified exact readback, and
    /// checked both frame CRC residuals. Receipt fields are public candidates and cannot prove
    /// those IO effects on their own.
    #[allow(unsafe_code)]
    pub unsafe fn record_flat7x_pair_io_success(
        &self,
        receipt: &Flat7xAuAppendReceiptCandidate,
    ) -> Result<OutputDurableAppendReceipt, OutputOwnerError> {
        let expected_au = self.identity.au_index.ok_or(OutputOwnerError::AuOrder)?;
        if receipt.attempt_id() != self.attempt_id
            || receipt.au_index() != expected_au
            || receipt.offset() != self.expected_offset
            || usize::try_from(receipt.bytes_written()).ok() != Some(self.frame_bytes.len())
            || receipt.readback_sha256() != &self.frame_sha256
            || receipt.frame_crc_residuals() != (0, 0)
            || !receipt.file_fsync()
            || !receipt.durable()
        {
            return Err(OutputOwnerError::DurableReceipt);
        }
        self.build_durable_append_receipt(
            receipt.write_calls().to_vec(),
            *receipt.readback_sha256(),
            0,
        )
    }

    #[cfg(test)]
    pub(crate) fn synthetic_durable_append_receipt(
        &self,
        write_calls: Vec<u64>,
        readback_sha256: [u8; 32],
        crc_residual: u16,
    ) -> Result<OutputDurableAppendReceipt, OutputOwnerError> {
        self.build_durable_append_receipt(write_calls, readback_sha256, crc_residual)
    }

    fn build_durable_append_receipt(
        &self,
        write_calls: Vec<u64>,
        readback_sha256: [u8; 32],
        crc_residual: u16,
    ) -> Result<OutputDurableAppendReceipt, OutputOwnerError> {
        let written = write_calls.iter().try_fold(0_u64, |sum, count| {
            if *count == 0 {
                return None;
            }
            sum.checked_add(*count)
        });
        let frame_bytes =
            u32::try_from(self.frame_bytes.len()).map_err(|_| OutputOwnerError::DurableReceipt)?;
        if written != Some(u64::from(frame_bytes))
            || readback_sha256 != self.frame_sha256
            || crc_residual != 0
        {
            return Err(OutputOwnerError::DurableReceipt);
        }
        Ok(OutputDurableAppendReceipt {
            proposal_sha256: self.proposal_sha256()?,
            attempt_id: self.attempt_id.clone(),
            au_index: self.identity.au_index.ok_or(OutputOwnerError::AuOrder)?,
            offset: self.expected_offset,
            bytes_written: frame_bytes,
            write_calls,
            readback_sha256,
            crc_residual,
            file_fsync: true,
            durable: true,
        })
    }

    /// Advance the tentative output clock only. No durable receipt exists until the batch is verified.
    pub fn stage_provisional_pair(
        self,
        pair: &Flat7xAuAppendProposal<'_>,
    ) -> Result<OutputSourceAfterProposal, OutputOwnerError> {
        let entry = pair.ledger_entry();
        if self.after_owner.configuration.flat7x_target().is_none()
            || pair.attempt_id() != self.attempt_id
            || Some(entry.au_index()) != self.identity.au_index
            || entry.offset() != self.expected_offset
            || entry.au_sha256() != &self.frame_sha256
            || entry.frame_crc_residuals() != (0, 0)
            || pair.bytes() != self.frame_bytes.as_ref()
            || self.after_owner.state_digest()? != self.proposed_after_sha256
        {
            return Err(OutputOwnerError::DurableReceipt);
        }
        Ok(OutputSourceAfterProposal {
            receipt: OutputSourceCommitReceipt::ProvisionalPair {
                au_index: entry.au_index(),
                offset: entry.offset(),
                length: entry.length(),
                sha256: self.frame_sha256,
            },
            durable_append_receipt: None,
            after_owner: self.after_owner,
        })
    }

    pub fn complete(
        self,
        receipt: OutputDurableAppendReceipt,
    ) -> Result<OutputSourceAfterProposal, OutputOwnerError> {
        if receipt.attempt_id != self.attempt_id
            || receipt.au_index != self.identity.au_index.ok_or(OutputOwnerError::AuOrder)?
            || receipt.offset != self.expected_offset
            || usize::try_from(receipt.bytes_written).ok() != Some(self.frame_bytes.len())
            || receipt.readback_sha256 != self.frame_sha256
            || receipt.crc_residual != 0
            || !receipt.file_fsync
            || !receipt.durable
            || receipt.proposal_sha256 != self.proposal_sha256()?
            || self.after_owner.state_digest()? != self.proposed_after_sha256
        {
            return Err(OutputOwnerError::DurableReceipt);
        }
        let after_owner = self.after_owner;
        let after_sha256 = after_owner.state_digest()?;
        let source_receipt = OutputOwnerCommitReceipt {
            before_sha256: self.before_state_sha256,
            after_sha256,
            au_index: receipt.au_index,
        };
        Ok(OutputSourceAfterProposal {
            receipt: OutputSourceCommitReceipt::Published(source_receipt),
            durable_append_receipt: Some(receipt),
            after_owner,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputDurableAppendReceipt {
    proposal_sha256: [u8; 32],
    attempt_id: String,
    au_index: PublishedAuIndex,
    offset: u64,
    bytes_written: u32,
    write_calls: Vec<u64>,
    readback_sha256: [u8; 32],
    crc_residual: u16,
    file_fsync: bool,
    durable: bool,
}

impl OutputDurableAppendReceipt {
    pub fn as_json(&self) -> Value {
        json!({
            "schema": "durable-append-receipt.v1",
            "proposal_sha256": hex_lower(&self.proposal_sha256),
            "attempt_id": self.attempt_id,
            "au_index": self.au_index.value(),
            "offset": self.offset,
            "bytes_written": self.bytes_written,
            "write_calls": self.write_calls,
            "readback_sha256": hex_lower(&self.readback_sha256),
            "crc_residual": self.crc_residual,
            "file_fsync": self.file_fsync,
            "durable": self.durable,
        })
    }

    pub const fn au_index(&self) -> PublishedAuIndex {
        self.au_index
    }

    pub fn attempt_id(&self) -> &str {
        &self.attempt_id
    }

    pub const fn offset(&self) -> u64 {
        self.offset
    }

    pub const fn bytes_written(&self) -> u32 {
        self.bytes_written
    }

    pub fn write_calls(&self) -> &[u64] {
        &self.write_calls
    }

    pub const fn readback_sha256(&self) -> &[u8; 32] {
        &self.readback_sha256
    }

    pub const fn crc_residual(&self) -> u16 {
        self.crc_residual
    }

    pub const fn file_fsync(&self) -> bool {
        self.file_fsync
    }

    pub const fn durable(&self) -> bool {
        self.durable
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputOwnerCommitReceipt {
    before_sha256: [u8; 32],
    after_sha256: [u8; 32],
    au_index: PublishedAuIndex,
}

impl OutputOwnerCommitReceipt {
    pub const fn before_sha256(&self) -> &[u8; 32] {
        &self.before_sha256
    }

    pub const fn after_sha256(&self) -> &[u8; 32] {
        &self.after_sha256
    }

    pub const fn au_index(&self) -> PublishedAuIndex {
        self.au_index
    }

    pub fn as_json(self) -> Value {
        json!({
            "schema": "output-owner-commit-receipt.v1",
            "owner_id": "output",
            "before_sha256": hex_lower(&self.before_sha256),
            "after_sha256": hex_lower(&self.after_sha256),
            "au_index": self.au_index.value(),
            "commit_count": 1,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputSourceCommitReceipt {
    Suppressed(OutputSuppressedSourceReceipt),
    Published(OutputOwnerCommitReceipt),
    ProvisionalPair {
        au_index: PublishedAuIndex,
        offset: u64,
        length: u32,
        sha256: [u8; 32],
    },
}

impl OutputSourceCommitReceipt {
    pub fn as_json(self) -> Value {
        match self {
            Self::Suppressed(receipt) => receipt.as_json(),
            Self::Published(receipt) => receipt.as_json(),
            Self::ProvisionalPair {
                au_index,
                offset,
                length,
                ..
            } => json!({
                "schema":"output-provisional-pair.v1", "au_index":au_index.value(), "offset":offset, "length":length, "durable":false
            }),
        }
    }
}

#[must_use]
#[derive(Debug)]
pub struct OutputSourceAfterProposal {
    receipt: OutputSourceCommitReceipt,
    durable_append_receipt: Option<OutputDurableAppendReceipt>,
    after_owner: OutputOwner,
}

impl OutputSourceAfterProposal {
    pub const fn receipt(&self) -> OutputSourceCommitReceipt {
        self.receipt
    }

    pub const fn durable_append_receipt(&self) -> Option<&OutputDurableAppendReceipt> {
        self.durable_append_receipt.as_ref()
    }

    pub fn after_owner(&self) -> &OutputOwner {
        &self.after_owner
    }

    pub fn into_after_owner(self) -> OutputOwner {
        self.after_owner
    }
}

#[must_use]
#[derive(Debug)]
pub struct OutputFinalizeProposal {
    attempt_id: String,
    staging_name: String,
    product_name: String,
    state_sha256: [u8; 32],
    expected_length: u64,
    ledger_sha256: [u8; 32],
    before_state_sha256: [u8; 32],
    before_state: OutputState,
    configuration: OutputConfiguration,
}

impl OutputFinalizeProposal {
    pub fn as_json(&self) -> Value {
        json!({
            "schema": "output-finalize-proposal.v1",
            "attempt_id": self.attempt_id,
            "staging_name": self.staging_name,
            "product_name": self.product_name,
            "state_sha256": hex_lower(&self.state_sha256),
            "expected_length": self.expected_length,
            "ledger_sha256": hex_lower(&self.ledger_sha256),
        })
    }

    pub fn attempt_id(&self) -> &str {
        &self.attempt_id
    }

    pub fn staging_name(&self) -> &str {
        &self.staging_name
    }

    pub fn product_name(&self) -> &str {
        &self.product_name
    }

    pub const fn expected_length(&self) -> u64 {
        self.expected_length
    }

    pub const fn state_sha256(&self) -> &[u8; 32] {
        &self.state_sha256
    }

    pub const fn before_state_sha256(&self) -> &[u8; 32] {
        &self.before_state_sha256
    }

    pub const fn before_generation(&self) -> u64 {
        self.before_state.generation
    }

    pub const fn ledger_sha256(&self) -> &[u8; 32] {
        &self.ledger_sha256
    }

    pub fn proposal_sha256(&self) -> Result<[u8; 32], OutputOwnerError> {
        let bytes =
            serde_json::to_vec(&self.as_json()).map_err(|_| OutputOwnerError::StateEncoding)?;
        Ok(sha256(&bytes))
    }

    /// Constructs the terminal receipt only after rename and parent-directory fsync.
    pub fn record_durable_io_success(
        &self,
        product_sha256: [u8; 32],
        product_length: u64,
    ) -> Result<OutputFinalExposureReceipt, OutputOwnerError> {
        if product_length != self.expected_length {
            return Err(OutputOwnerError::FinalizeReceipt);
        }
        Ok(OutputFinalExposureReceipt {
            proposal_sha256: self.proposal_sha256()?,
            attempt_id: self.attempt_id.clone(),
            product_sha256,
            product_length,
            atomic_replace: true,
            parent_fsync: true,
        })
    }

    pub fn complete(
        self,
        receipt: OutputFinalExposureReceipt,
    ) -> Result<OutputFinalizedProposal, OutputOwnerError> {
        if receipt.proposal_sha256 != self.proposal_sha256()?
            || receipt.attempt_id != self.attempt_id
            || receipt.product_length != self.expected_length
            || !receipt.atomic_replace
            || !receipt.parent_fsync
        {
            return Err(OutputOwnerError::FinalizeReceipt);
        }
        let mut after_state = self.before_state;
        after_state.finalized = true;
        after_state.final_product_sha256 = Some(receipt.product_sha256);
        Ok(OutputFinalizedProposal {
            receipt,
            after_owner: OutputOwner {
                configuration: self.configuration,
                state: after_state,
                snapshot: std::sync::OnceLock::default(),
            },
            before_state_sha256: self.before_state_sha256,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputFinalExposureReceipt {
    proposal_sha256: [u8; 32],
    attempt_id: String,
    product_sha256: [u8; 32],
    product_length: u64,
    atomic_replace: bool,
    parent_fsync: bool,
}

impl OutputFinalExposureReceipt {
    pub fn as_json(&self) -> Value {
        json!({
            "schema": "final-exposure-receipt.v1",
            "proposal_sha256": hex_lower(&self.proposal_sha256),
            "attempt_id": self.attempt_id,
            "product_sha256": hex_lower(&self.product_sha256),
            "product_length": self.product_length,
            "atomic_replace": self.atomic_replace,
            "parent_fsync": self.parent_fsync,
        })
    }

    pub const fn product_sha256(&self) -> &[u8; 32] {
        &self.product_sha256
    }

    pub const fn product_length(&self) -> u64 {
        self.product_length
    }
}

#[must_use]
#[derive(Debug)]
pub struct OutputFinalizedProposal {
    receipt: OutputFinalExposureReceipt,
    after_owner: OutputOwner,
    before_state_sha256: [u8; 32],
}

impl OutputFinalizedProposal {
    pub const fn receipt(&self) -> &OutputFinalExposureReceipt {
        &self.receipt
    }

    pub const fn before_state_sha256(&self) -> &[u8; 32] {
        &self.before_state_sha256
    }

    pub fn after_owner(&self) -> &OutputOwner {
        &self.after_owner
    }

    pub fn into_after_owner(self) -> OutputOwner {
        self.after_owner
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

fn append_text(bytes: &mut Vec<u8>, value: &str) -> Result<(), OutputOwnerError> {
    let encoded = value.as_bytes();
    bytes.extend_from_slice(
        &u16::try_from(encoded.len())
            .map_err(|_| OutputOwnerError::OutputNameTooLong)?
            .to_le_bytes(),
    );
    bytes.extend_from_slice(encoded);
    Ok(())
}

fn ledger_preimage(ledger: &OutputLedger) -> Result<Vec<u8>, OutputOwnerError> {
    let mut bytes = b"OutputDurableLedgerV1\0".to_vec();
    bytes.extend_from_slice(
        &u32::try_from(ledger.len())
            .map_err(|_| OutputOwnerError::StateEncoding)?
            .to_le_bytes(),
    );
    for entry in ledger.iter() {
        entry.append_bytes(&mut bytes);
    }
    Ok(bytes)
}

#[cfg(test)]
mod ledger_tests {
    use super::*;

    fn entry(index: u64, hash: u8) -> LedgerEntry {
        LedgerEntry {
            au_index: PublishedAuIndex::new(index),
            offset: index * 2560,
            length: 2560,
            frame_sha256: [hash; 32],
            crc_residual: 0,
        }
    }

    #[test]
    fn canonical_pages_match_ordered_entries_across_page_boundaries() {
        let mut state = OutputState {
            profile_id: "test".into(),
            provider_sha256: [5; 32],
            attempt_id: "test".into(),
            staging_name: "test".into(),
            generation: 0,
            next_source_index: CodecSourceIndex::new(0),
            published_au_count: 0,
            durable_length: 0,
            ledger: OutputLedger::default(),
            finalized: false,
            product_name: "test".into(),
            final_product_sha256: None,
        };
        for index in 0..=1025 {
            if [0, 1, 127, 128, 129, 255, 256, 1025].contains(&index) {
                let bytes = state.canonical_bytes().unwrap();

                let mut expected = state.header().unwrap();
                for item in state.ledger.iter() {
                    item.append_bytes(&mut expected);
                }
                state.append_final_fields(&mut expected).unwrap();
                assert_eq!(bytes, expected);
            }
            state.ledger.push(entry(index, index as u8));
        }
        state.finalized = true;
        state.final_product_sha256 = Some([11; 32]);
        let actual = state.canonical_bytes().unwrap();
        let mut expected = state.header().unwrap();
        for item in state.ledger.iter() {
            item.append_bytes(&mut expected);
        }
        state.append_final_fields(&mut expected).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn compact_pair_root_tracks_order_and_rejects_changed_history() {
        let mut ledger = OutputLedger::pair_ledger();
        let mut original = OutputLedger::default();
        let mut expected = sha256(b"Flat7xPairLedgerV1\0");
        for index in 0..=512 {
            let item = entry(index, index as u8);
            let mut bytes = expected.to_vec();
            item.append_bytes(&mut bytes);
            expected = sha256(&bytes);
            ledger.push(item.clone());
            original.push(item);
            assert_eq!(ledger.pair_root, Some(expected));
            if matches!(index, 0 | 127 | 128 | 255 | 256 | 512) {
                ledger.check_pair_root().unwrap();
                assert_eq!(
                    ledger_preimage(&ledger).unwrap(),
                    ledger_preimage(&original).unwrap()
                );
            }
        }
        assert!(ledger.encoded_pages.is_empty());
        let mut other = ledger.clone();
        other.push(entry(513, 1));
        assert_ne!(ledger.pair_root, other.pair_root);
        ledger.check_pair_root().unwrap();
        ledger.tail[0].frame_sha256[0] ^= 1;
        assert!(matches!(
            ledger.check_pair_root(),
            Err(OutputOwnerError::FinalizeLedger)
        ));
    }

    #[test]
    fn owner_reuses_only_the_same_immutable_snapshot() {
        let config = OutputConfiguration::from_provider_json(
            include_bytes!("../../tests/fixtures/output_owner/synthetic-output-provider.json"),
            15360,
            "test",
            "test.ec3",
        )
        .unwrap();
        let owner = OutputOwner::cold(config);
        let before = owner.state_reference().unwrap();
        let again = owner.state_reference().unwrap();
        assert!(Arc::ptr_eq(&before.canonical, &again.canonical));
        assert_eq!(before.state_sha256(), &sha256(before.canonical_bytes()));
        assert_eq!(
            before.gtc_snapshot().unwrap().state_sha256(),
            *before.state_sha256()
        );
        let mut newer = owner.state.clone();
        newer.generation = 1;
        let newer_owner = OutputOwner {
            configuration: owner.configuration.clone(),
            state: newer,
            snapshot: std::sync::OnceLock::default(),
        };
        let after = newer_owner.state_reference().unwrap();
        assert_ne!(before.state_sha256(), after.state_sha256());
        assert_eq!(after.state_sha256(), &sha256(after.canonical_bytes()));
    }

    #[test]
    fn concurrent_proposals_keep_chronological_and_independent_ledger_snapshots() {
        let mut before = OutputLedger::default();
        for index in 0..255 {
            before.push(entry(index, 0));
        }
        let original = ledger_preimage(&before).unwrap();
        let mut first = before.clone();
        let mut second = before.clone();
        first.push(entry(255, 1));
        second.push(entry(255, 2));
        assert_eq!(before.len(), 255);
        assert_eq!(ledger_preimage(&before).unwrap(), original);
        for (ledger, hash) in [(&first, 1), (&second, 2)] {
            assert_eq!(ledger.len(), 256);
            assert!(Arc::ptr_eq(&before.pages[0], &ledger.pages[0]));
            assert!(
                ledger
                    .iter()
                    .enumerate()
                    .all(|(i, e)| e.au_index.value() == i as u64)
            );
            assert_eq!(ledger.iter().last(), Some(&entry(255, hash)));
        }
        assert_ne!(
            ledger_preimage(&first).unwrap(),
            ledger_preimage(&second).unwrap()
        );
    }
}
