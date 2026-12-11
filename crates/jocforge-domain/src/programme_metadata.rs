// pattern: Functional Core
//! Identifies the input behind frozen programme metadata for a measured file or live epoch.

use std::{fmt, sync::Arc};

use sha2::{Digest, Sha256};

use crate::{
    drc::NoneDrcOwnerRoot,
    frontend::job_configuration::{CustomDialnorm, SelectedDrcProfile},
    joc::emdf::id1_configuration::Id1ProgrammeConfiguration,
    meter::prepared_job_identity::PreparedJobInputIdentity,
    transaction::{AttemptId, ProgrammeId},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgrammeMetadataOrigin {
    Measured {
        terminal_meter_sha256: [u8; 32],
    },
    Declared {
        epoch: u64,
        declaration_sha256: [u8; 32],
    },
}

impl ProgrammeMetadataOrigin {
    pub const fn meter_terminal_sha256(&self) -> Option<&[u8; 32]> {
        match self {
            Self::Measured {
                terminal_meter_sha256,
            } => Some(terminal_meter_sha256),
            Self::Declared { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclaredMetadataError {
    EpochIdentity,
    MissingDialnorm,
    MissingDrcProfiles,
}

impl fmt::Display for DeclaredMetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EpochIdentity => "programme and attempt must match the live PCM epoch",
            Self::MissingDialnorm => "live PCM requires an explicit fixed dialnorm",
            Self::MissingDrcProfiles => "live PCM requires explicit line and RF DRC profiles",
        })
    }
}
impl std::error::Error for DeclaredMetadataError {}

/// Caller-declared dialnorm and DRC bound to one admitted live source descriptor and epoch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeclaredProgrammeMetadata {
    programme: ProgrammeId,
    attempt: AttemptId,
    identity: Arc<PreparedJobInputIdentity>,
    dialnorm: CustomDialnorm,
    drc_profiles: [SelectedDrcProfile; 2],
    origin: ProgrammeMetadataOrigin,
}

impl DeclaredProgrammeMetadata {
    pub fn new(
        programme: ProgrammeId,
        attempt: AttemptId,
        identity: Arc<PreparedJobInputIdentity>,
    ) -> Result<Self, DeclaredMetadataError> {
        let epoch = identity
            .live_pcm_epoch()
            .ok_or(DeclaredMetadataError::EpochIdentity)?;
        if !identity.matches_live_programme(&programme, attempt) {
            return Err(DeclaredMetadataError::EpochIdentity);
        }
        let config = identity.normalized_configuration();
        let dialnorm = config
            .custom_dialnorm()
            .ok_or(DeclaredMetadataError::MissingDialnorm)?;
        let drc_profiles = identity
            .pcm_drc_profiles()
            .ok_or(DeclaredMetadataError::MissingDrcProfiles)?;
        let mut digest = Sha256::new();
        digest.update(b"jocforge.live-programme-metadata.v1\0");
        digest.update(identity.resource().input_sha256());
        digest.update(config.config_sha256());
        digest.update(epoch.to_be_bytes());
        digest.update([dialnorm.code()]);
        for profile in drc_profiles {
            digest.update(profile.xml_value().as_bytes());
            digest.update([0]);
        }
        let origin = ProgrammeMetadataOrigin::Declared {
            epoch,
            declaration_sha256: digest.finalize().into(),
        };
        Ok(Self {
            programme,
            attempt,
            identity,
            dialnorm,
            drc_profiles,
            origin,
        })
    }

    pub fn programme(&self) -> &ProgrammeId {
        &self.programme
    }
    pub const fn attempt(&self) -> AttemptId {
        self.attempt
    }
    pub fn identity(&self) -> &Arc<PreparedJobInputIdentity> {
        &self.identity
    }
    pub const fn dialnorm(&self) -> CustomDialnorm {
        self.dialnorm
    }
    pub const fn drc_profiles(&self) -> [SelectedDrcProfile; 2] {
        self.drc_profiles
    }
    pub const fn origin(&self) -> ProgrammeMetadataOrigin {
        self.origin
    }

    /// Broadcasts the same immutable declaration to the DRC and ID1 owners.
    pub fn into_parts(self) -> (NoneDrcOwnerRoot, Id1ProgrammeConfiguration) {
        let dynamics = NoneDrcOwnerRoot::from_declared_metadata(&self);
        (dynamics, Id1ProgrammeConfiguration::Declared(self))
    }
}
