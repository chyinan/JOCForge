// pattern: Functional Core
//! Pure identity projection for one admitted prepared job input.

use crate::frontend::{
    channel_scene::{CHANNEL_SCENE_SCHEMA, ChannelScene},
    job_configuration::{CustomDialnorm, SelectedDrcProfile, SelectedInputKind},
    pcm_format::{PcmContainer, PcmSampleFormat},
};
use crate::transaction::{AttemptId, ProgrammeId};
use sha2::{Digest, Sha256};

/// Identity of the complete validated resource snapshot shared by meter and main.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedInputResourceIdentity {
    input_sha256: [u8; 32],
    resource_bytes: u64,
}

impl PreparedInputResourceIdentity {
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

/// Immutable metadata-chunk provenance into the same validated resource.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedAdmChunkSpan {
    chunk_id: [u8; 4],
    payload_offset: u64,
    payload_bytes: u64,
    payload_sha256: [u8; 32],
}

impl PreparedAdmChunkSpan {
    pub const fn new(
        chunk_id: [u8; 4],
        payload_offset: u64,
        payload_bytes: u64,
        payload_sha256: [u8; 32],
    ) -> Self {
        Self {
            chunk_id,
            payload_offset,
            payload_bytes,
            payload_sha256,
        }
    }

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

/// Parsed ADM provenance, anchored to its parent resource and exact chunk spans.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedAdmGraphProvenance {
    parent_resource: PreparedInputResourceIdentity,
    axml: PreparedAdmChunkSpan,
    chna: PreparedAdmChunkSpan,
    dbmd: PreparedAdmChunkSpan,
}

impl PreparedAdmGraphProvenance {
    pub const fn new(
        parent_resource: PreparedInputResourceIdentity,
        axml: PreparedAdmChunkSpan,
        chna: PreparedAdmChunkSpan,
        dbmd: PreparedAdmChunkSpan,
    ) -> Self {
        Self {
            parent_resource,
            axml,
            chna,
            dbmd,
        }
    }

    pub const fn parent_resource(self) -> PreparedInputResourceIdentity {
        self.parent_resource
    }

    pub const fn axml(self) -> PreparedAdmChunkSpan {
        self.axml
    }

    pub const fn chna(self) -> PreparedAdmChunkSpan {
        self.chna
    }

    pub const fn dbmd(self) -> PreparedAdmChunkSpan {
        self.dbmd
    }
}

/// Hash-bound normalized F01E identity plus the raw XML and selected input kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NormalizedJobConfigurationIdentity {
    config_sha256: [u8; 32],
    job_xml_sha256: Option<[u8; 32]>,
    selected_input_kind: SelectedInputKind,
    custom_dialnorm: Option<CustomDialnorm>,
}

impl NormalizedJobConfigurationIdentity {
    pub const fn new(
        config_sha256: [u8; 32],
        job_xml_sha256: [u8; 32],
        selected_input_kind: SelectedInputKind,
    ) -> Self {
        Self {
            config_sha256,
            job_xml_sha256: Some(job_xml_sha256),
            selected_input_kind,
            custom_dialnorm: None,
        }
    }

    pub const fn config_sha256(self) -> [u8; 32] {
        self.config_sha256
    }

    pub const fn job_xml_sha256(self) -> Option<[u8; 32]> {
        self.job_xml_sha256
    }

    #[must_use]
    pub const fn with_custom_dialnorm(mut self, level: Option<CustomDialnorm>) -> Self {
        self.custom_dialnorm = level;
        self
    }

    pub const fn custom_dialnorm(self) -> Option<CustomDialnorm> {
        self.custom_dialnorm
    }

    pub const fn selected_input_kind(self) -> SelectedInputKind {
        self.selected_input_kind
    }

    pub const fn selected_input_label(self) -> &'static str {
        self.selected_input_kind.selected_label()
    }
}

/// Structural identity failures in the projection derived from one admitted input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparedJobInputIdentityError {
    InputKindMismatch,
    InvalidPcmExtent,
    InvalidPcmFormat,
    InvalidProgrammeMetadata,
    GraphResourceMismatch,
    ChunkIdentityMismatch,
    ChunkSpanOverflow,
    ChunkOutsideResource,
}

/// Declared interpretation of the exact resource bytes consumed by the offline PCM passes.
#[derive(Clone, Debug)]
pub struct PreparedPcmProvenance {
    scene: ChannelScene,
    container: PcmContainer,
    format: PcmSampleFormat,
    valid_bits: u16,
    source_samples: u64,
}

impl PartialEq for PreparedPcmProvenance {
    fn eq(&self, other: &Self) -> bool {
        self.container == other.container
            && self.format == other.format
            && self.valid_bits == other.valid_bits
            && self.source_samples == other.source_samples
            && self.scene.layout() == other.scene.layout()
            && self.scene.order() == other.scene.order()
    }
}

impl Eq for PreparedPcmProvenance {}

impl PreparedPcmProvenance {
    pub fn new(
        scene: ChannelScene,
        container: PcmContainer,
        format: PcmSampleFormat,
        valid_bits: u16,
        source_samples: u64,
    ) -> Result<Self, PreparedJobInputIdentityError> {
        if source_samples == 0 {
            return Err(PreparedJobInputIdentityError::InvalidPcmExtent);
        }
        if valid_bits == 0
            || valid_bits > format.bits()
            || (container == PcmContainer::Raw || format == PcmSampleFormat::F32Le)
                && valid_bits != format.bits()
        {
            return Err(PreparedJobInputIdentityError::InvalidPcmFormat);
        }
        Ok(Self {
            scene,
            container,
            format,
            valid_bits,
            source_samples,
        })
    }

    pub const fn scene(&self) -> &ChannelScene {
        &self.scene
    }
    pub const fn container(&self) -> PcmContainer {
        self.container
    }
    pub const fn format(&self) -> PcmSampleFormat {
        self.format
    }
    pub const fn valid_bits(&self) -> u16 {
        self.valid_bits
    }
    pub const fn source_samples(&self) -> u64 {
        self.source_samples
    }
}

#[derive(Clone, Debug)]
struct StreamScene(ChannelScene);

impl PartialEq for StreamScene {
    fn eq(&self, other: &Self) -> bool {
        self.0.layout() == other.0.layout() && self.0.order() == other.0.order()
    }
}
impl Eq for StreamScene {}

#[derive(Clone, Debug, Eq, PartialEq)]
enum InputProvenance {
    Stream {
        scene: StreamScene,
        programme: ProgrammeId,
        attempt: AttemptId,
        epoch: u64,
        drc_profiles: [SelectedDrcProfile; 2],
    },
    Adm(PreparedAdmGraphProvenance),
    Pcm {
        source: PreparedPcmProvenance,
        drc_profiles: [SelectedDrcProfile; 2],
    },
}

/// One immutable, I/O-free identity projection derived from a single admitted job input.
///
/// This carries no path or file handle. It is provenance for a future meter-finalization
/// proposal; it does not itself mint a measurement receipt or authorize a parent commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedJobInputIdentity {
    resource: PreparedInputResourceIdentity,
    normalized_configuration: NormalizedJobConfigurationIdentity,
    provenance: InputProvenance,
}

impl PreparedJobInputIdentity {
    pub fn new(
        resource: PreparedInputResourceIdentity,
        normalized_configuration: NormalizedJobConfigurationIdentity,
        graph_provenance: PreparedAdmGraphProvenance,
    ) -> Result<Self, PreparedJobInputIdentityError> {
        if !normalized_configuration.selected_input_kind().is_adm_bwf() {
            return Err(PreparedJobInputIdentityError::InputKindMismatch);
        }
        if graph_provenance.parent_resource() != resource {
            return Err(PreparedJobInputIdentityError::GraphResourceMismatch);
        }

        validate_chunk_span(resource, graph_provenance.axml(), *b"axml")?;
        validate_chunk_span(resource, graph_provenance.chna(), *b"chna")?;
        validate_chunk_span(resource, graph_provenance.dbmd(), *b"dbmd")?;

        Ok(Self {
            resource,
            normalized_configuration,
            provenance: InputProvenance::Adm(graph_provenance),
        })
    }

    /// Binds a 48 kHz, whole-programme PCM resource to the settings used by both passes.
    pub fn for_pcm(
        resource: PreparedInputResourceIdentity,
        provenance: PreparedPcmProvenance,
        line_drc: SelectedDrcProfile,
        rf_drc: SelectedDrcProfile,
    ) -> Result<Self, PreparedJobInputIdentityError> {
        Self::for_pcm_with_dialnorm(resource, provenance, line_drc, rf_drc, None)
    }

    /// Admits a measured fixed programme with an optional playback level.
    pub fn for_pcm_with_dialnorm(
        resource: PreparedInputResourceIdentity,
        provenance: PreparedPcmProvenance,
        line_drc: SelectedDrcProfile,
        rf_drc: SelectedDrcProfile,
        dialnorm_db: Option<i8>,
    ) -> Result<Self, PreparedJobInputIdentityError> {
        let custom_dialnorm = dialnorm_db
            .map(|level| {
                CustomDialnorm::from_decibels(level)
                    .ok_or(PreparedJobInputIdentityError::InvalidProgrammeMetadata)
            })
            .transpose()?;
        let pcm_bytes = provenance
            .source_samples
            .checked_mul(provenance.scene.order().len() as u64)
            .and_then(|samples| samples.checked_mul(u64::from(provenance.format.bits() / 8)))
            .ok_or(PreparedJobInputIdentityError::InvalidPcmExtent)?;
        match provenance.container {
            PcmContainer::Raw if pcm_bytes != resource.resource_bytes() => {
                return Err(PreparedJobInputIdentityError::InvalidPcmExtent);
            }
            PcmContainer::Wave if pcm_bytes >= resource.resource_bytes() => {
                return Err(PreparedJobInputIdentityError::InvalidPcmExtent);
            }
            _ => (),
        }
        let mut hash = Sha256::new();
        hash.update(b"jocforge.fixed-pcm.configuration.v1\0fixed-scene-oar-5.1-v1\0bs1770-4\0dialogue-off\0");
        if let Some(level) = custom_dialnorm {
            hash.update(b"custom-dialnorm\0");
            hash.update([level.code()]);
        } else {
            hash.update(b"auto-dialnorm\0");
        }
        hash.update(b"full-programme\0no-leading-or-trailing-silence\0default-trims\0");
        hash.update(48_000_u32.to_le_bytes());
        for field in [
            CHANNEL_SCENE_SCHEMA,
            match provenance.container {
                PcmContainer::Raw => "raw",
                PcmContainer::Wave => "wave",
            },
            &provenance.format.to_string(),
            &provenance.scene.layout().to_string(),
            line_drc.xml_value(),
            rf_drc.xml_value(),
        ] {
            hash.update(field.as_bytes());
            hash.update([0]);
        }
        hash.update(provenance.valid_bits.to_le_bytes());
        hash.update(provenance.source_samples.to_le_bytes());
        for role in provenance.scene.order() {
            hash.update(role.to_string().as_bytes());
            hash.update([0]);
        }
        Ok(Self {
            resource,
            normalized_configuration: NormalizedJobConfigurationIdentity {
                config_sha256: hash.finalize().into(),
                job_xml_sha256: None,
                selected_input_kind: SelectedInputKind::FixedPcm,
                custom_dialnorm,
            },
            provenance: InputProvenance::Pcm {
                source: provenance,
                drc_profiles: [line_drc, rf_drc],
            },
        })
    }

    /// Admits a live 48 kHz f32 speaker stream. Its resource identity covers the
    /// immutable epoch declaration; accepted sample extents advance at the callback boundary.
    pub fn for_pcm_stream(
        programme: ProgrammeId,
        attempt: AttemptId,
        epoch: u64,
        scene: &ChannelScene,
        dialnorm_db: i8,
        drc_profiles: [SelectedDrcProfile; 2],
    ) -> Result<Self, PreparedJobInputIdentityError> {
        let dialnorm = CustomDialnorm::from_decibels(dialnorm_db)
            .ok_or(PreparedJobInputIdentityError::InvalidProgrammeMetadata)?;
        if drc_profiles.contains(&SelectedDrcProfile::Speech) {
            return Err(PreparedJobInputIdentityError::InvalidProgrammeMetadata);
        }
        let mut descriptor = b"jocforge.fixed-pcm.epoch.v1\0".to_vec();
        descriptor.extend_from_slice(programme.as_str().as_bytes());
        descriptor.push(0);
        descriptor.extend_from_slice(&attempt.value().to_le_bytes());
        descriptor.extend_from_slice(&epoch.to_le_bytes());
        descriptor.extend_from_slice(CHANNEL_SCENE_SCHEMA.as_bytes());
        descriptor.push(0);
        descriptor.extend_from_slice(scene.layout().label().as_bytes());
        descriptor.push(0);
        for role in scene.order() {
            descriptor.extend_from_slice(role.label().as_bytes());
            descriptor.push(0);
        }
        let resource = PreparedInputResourceIdentity::new(
            Sha256::digest(&descriptor).into(),
            descriptor.len() as u64,
        );
        let mut config = Sha256::new();
        config.update(b"jocforge.fixed-pcm.live.config.v1\0f32-48000\0declared-dialnorm\0");
        config.update(resource.input_sha256());
        config.update([dialnorm.code()]);
        for profile in drc_profiles {
            config.update(profile.xml_value().as_bytes());
            config.update([0]);
        }
        Ok(Self {
            resource,
            normalized_configuration: NormalizedJobConfigurationIdentity {
                config_sha256: config.finalize().into(),
                job_xml_sha256: None,
                selected_input_kind: SelectedInputKind::FixedPcm,
                custom_dialnorm: Some(dialnorm),
            },
            provenance: InputProvenance::Stream {
                scene: StreamScene(scene.clone()),
                programme,
                attempt,
                epoch,
                drc_profiles,
            },
        })
    }

    pub const fn is_live_pcm(&self) -> bool {
        matches!(&self.provenance, InputProvenance::Stream { .. })
    }

    pub const fn live_pcm_epoch(&self) -> Option<u64> {
        match self.provenance {
            InputProvenance::Stream { epoch, .. } => Some(epoch),
            _ => None,
        }
    }

    pub fn matches_live_programme(
        &self,
        expected: &ProgrammeId,
        expected_attempt: AttemptId,
    ) -> bool {
        matches!(&self.provenance, InputProvenance::Stream { programme, attempt, .. } if programme == expected && *attempt == expected_attempt)
    }

    pub const fn resource(&self) -> PreparedInputResourceIdentity {
        self.resource
    }

    pub const fn normalized_configuration(&self) -> NormalizedJobConfigurationIdentity {
        self.normalized_configuration
    }

    pub const fn graph_provenance(&self) -> Option<&PreparedAdmGraphProvenance> {
        match &self.provenance {
            InputProvenance::Adm(graph) => Some(graph),
            InputProvenance::Pcm { .. } | InputProvenance::Stream { .. } => None,
        }
    }

    /// Physical roles and their stationary targets for an admitted file or stream epoch.
    pub const fn pcm_scene(&self) -> Option<&ChannelScene> {
        match &self.provenance {
            InputProvenance::Pcm { source, .. } => Some(source.scene()),
            InputProvenance::Stream { scene, .. } => Some(&scene.0),
            InputProvenance::Adm(_) => None,
        }
    }

    pub const fn pcm_provenance(&self) -> Option<&PreparedPcmProvenance> {
        match &self.provenance {
            InputProvenance::Pcm { source, .. } => Some(source),
            _ => None,
        }
    }

    /// The line and RF settings included in the fixed-layout measurement configuration.
    pub const fn pcm_drc_profiles(&self) -> Option<[SelectedDrcProfile; 2]> {
        match &self.provenance {
            InputProvenance::Pcm { drc_profiles, .. }
            | InputProvenance::Stream { drc_profiles, .. } => Some(*drc_profiles),
            InputProvenance::Adm(_) => None,
        }
    }
}

fn validate_chunk_span(
    resource: PreparedInputResourceIdentity,
    span: PreparedAdmChunkSpan,
    expected_chunk_id: [u8; 4],
) -> Result<(), PreparedJobInputIdentityError> {
    if span.chunk_id() != expected_chunk_id {
        return Err(PreparedJobInputIdentityError::ChunkIdentityMismatch);
    }
    let end = span
        .payload_offset()
        .checked_add(span.payload_bytes())
        .ok_or(PreparedJobInputIdentityError::ChunkSpanOverflow)?;
    if end > resource.resource_bytes() {
        return Err(PreparedJobInputIdentityError::ChunkOutsideResource);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_resource(sha256: [u8; 32]) -> PreparedInputResourceIdentity {
        PreparedInputResourceIdentity::new(sha256, 1_000)
    }

    fn configuration() -> NormalizedJobConfigurationIdentity {
        NormalizedJobConfigurationIdentity::new([0x22; 32], [0x33; 32], SelectedInputKind::Adm)
    }

    fn graph(parent_resource: PreparedInputResourceIdentity) -> PreparedAdmGraphProvenance {
        PreparedAdmGraphProvenance::new(
            parent_resource,
            PreparedAdmChunkSpan::new(*b"axml", 100, 50, [0x41; 32]),
            PreparedAdmChunkSpan::new(*b"chna", 200, 30, [0x42; 32]),
            PreparedAdmChunkSpan::new(*b"dbmd", 300, 40, [0x43; 32]),
        )
    }

    #[test]
    fn pcm_identity_binds_the_resource_extent_format_and_physical_order() {
        use crate::frontend::channel_scene::ChannelLayout;
        let layout = ChannelLayout::FiveOne;
        let scene = ChannelScene::new(layout, layout.speakers()).unwrap();
        let bytes = [0x12; 36];
        let resource =
            PreparedInputResourceIdentity::new(Sha256::digest(bytes).into(), bytes.len() as u64);
        let pcm = |scene| {
            PreparedPcmProvenance::new(scene, PcmContainer::Raw, PcmSampleFormat::S24Le, 24, 2)
                .unwrap()
        };
        let identity = |resource, pcm| {
            PreparedJobInputIdentity::for_pcm(
                resource,
                pcm,
                SelectedDrcProfile::None,
                SelectedDrcProfile::None,
            )
        };
        let declared = identity(resource, pcm(scene.clone())).unwrap();
        let with_level = |level| {
            PreparedJobInputIdentity::for_pcm_with_dialnorm(
                resource,
                pcm(scene.clone()),
                SelectedDrcProfile::None,
                SelectedDrcProfile::None,
                Some(level),
            )
        };
        let custom = with_level(-24).unwrap().normalized_configuration();
        assert_eq!(custom.custom_dialnorm().unwrap().code(), 24);
        assert_ne!(
            custom.config_sha256(),
            declared.normalized_configuration().config_sha256()
        );
        assert_ne!(
            custom.config_sha256(),
            with_level(-23)
                .unwrap()
                .normalized_configuration()
                .config_sha256()
        );
        for invalid in [-32, 0, 1] {
            assert!(with_level(invalid).is_err());
        }
        let mut swapped = layout.speakers().to_vec();
        swapped.swap(0, 1);
        let reordered =
            identity(resource, pcm(ChannelScene::new(layout, &swapped).unwrap())).unwrap();
        assert_eq!(declared.resource(), reordered.resource());
        assert_ne!(
            declared.normalized_configuration().config_sha256(),
            reordered.normalized_configuration().config_sha256()
        );
        assert_eq!(declared.pcm_provenance().unwrap().source_samples(), 2);
        assert!(declared.graph_provenance().is_none());
        assert!(
            declared
                .normalized_configuration()
                .job_xml_sha256()
                .is_none()
        );
        let truncated = PreparedInputResourceIdentity::new(resource.input_sha256(), 35);
        assert_eq!(
            identity(truncated, pcm(scene)),
            Err(PreparedJobInputIdentityError::InvalidPcmExtent)
        );
    }

    #[test]
    fn identity_projection_keeps_resource_config_and_graph_nested() {
        let resource = make_resource([0x11; 32]);
        let config = configuration();
        let graph = graph(resource);
        let identity = PreparedJobInputIdentity::new(resource, config, graph).unwrap();

        assert_eq!(identity.resource(), resource);
        assert_eq!(identity.normalized_configuration(), config);
        assert_eq!(
            identity.normalized_configuration().selected_input_label(),
            "adm"
        );
        assert_eq!(
            identity.graph_provenance().unwrap().parent_resource(),
            resource
        );
        assert_eq!(
            identity.graph_provenance().unwrap().axml().payload_offset(),
            100
        );
    }

    #[test]
    fn a_graph_from_another_resource_is_rejected() {
        let resource = make_resource([0x11; 32]);
        let foreign_resource = make_resource([0x77; 32]);
        assert_eq!(
            PreparedJobInputIdentity::new(resource, configuration(), graph(foreign_resource)),
            Err(PreparedJobInputIdentityError::GraphResourceMismatch)
        );
    }

    #[test]
    fn chunk_kinds_and_resource_bounds_are_preflighted() {
        let resource = make_resource([0x11; 32]);
        let bad_kind = PreparedAdmGraphProvenance::new(
            resource,
            PreparedAdmChunkSpan::new(*b"chna", 100, 50, [0x41; 32]),
            graph(resource).chna(),
            graph(resource).dbmd(),
        );
        assert_eq!(
            PreparedJobInputIdentity::new(resource, configuration(), bad_kind),
            Err(PreparedJobInputIdentityError::ChunkIdentityMismatch)
        );

        let out_of_bounds = PreparedAdmGraphProvenance::new(
            resource,
            PreparedAdmChunkSpan::new(*b"axml", 990, 20, [0x41; 32]),
            graph(resource).chna(),
            graph(resource).dbmd(),
        );
        assert_eq!(
            PreparedJobInputIdentity::new(resource, configuration(), out_of_bounds),
            Err(PreparedJobInputIdentityError::ChunkOutsideResource)
        );

        let overflow = PreparedAdmGraphProvenance::new(
            resource,
            PreparedAdmChunkSpan::new(*b"axml", u64::MAX, 1, [0x41; 32]),
            graph(resource).chna(),
            graph(resource).dbmd(),
        );
        assert_eq!(
            PreparedJobInputIdentity::new(resource, configuration(), overflow),
            Err(PreparedJobInputIdentityError::ChunkSpanOverflow)
        );
    }
}
