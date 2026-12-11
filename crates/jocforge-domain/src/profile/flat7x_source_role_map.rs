// pattern: Functional Core
//! Replaceable profile-specific ADM-row routing for Flat7x I0/D0 and JOC source roles.
//!
//! The `PhysicalHostIndex` values come from the admitted ADM graph and address RIFF PCM rows.
//! The D0 `chanmap` locations use ETSI's separate MSB-indexed 16-bit domain. JOC reconstruction
//! JOC carrier roles have their own row bindings; codec coded-row order remains separate.
//!
//! Bed roles identify the carrier order. The CLI renders objects and height beds into that
//! layout before staging the I0 compatibility mix, D0 audio and seven reconstruction inputs.

use crate::frontend::channel_scene::{ChannelLayout, ChannelRoute, ChannelScene, SpeakerRole};
use crate::frontend::normal_control_snapshot::NormalControlRow;
use std::collections::BTreeMap;

use crate::frontend::selected_adm_graph::{PhysicalHostIndex, SelectedAdmGraph, SelectedTrackKind};

use super::{DependentChannelMap, Flat7xI0D0TargetPlan};

use super::JocReconstructionLayout;
const D0_TARGET_CHANNEL_MAP: u16 = 0x1a00;
const PCM_SAMPLES_PER_SOURCE: usize = 1_536;
const I0_ROLE_ROWS: [(Flat7xI0CarrierRole, &str); 6] = [
    (Flat7xI0CarrierRole::Left, "front_left"),
    (Flat7xI0CarrierRole::Center, "front_center"),
    (Flat7xI0CarrierRole::Right, "front_right"),
    (Flat7xI0CarrierRole::LeftSurround, "side_left"),
    (Flat7xI0CarrierRole::RightSurround, "side_right"),
    (Flat7xI0CarrierRole::LowFrequencyEffects, "lfe"),
];
const JOC_CARRIER_ROLE_ROWS: [(Flat7xJocCarrierRole, &str); 7] = [
    (Flat7xJocCarrierRole::Left, "front_left"),
    (Flat7xJocCarrierRole::Right, "front_right"),
    (Flat7xJocCarrierRole::Center, "front_center"),
    (Flat7xJocCarrierRole::LeftSurround, "side_left"),
    (Flat7xJocCarrierRole::RightSurround, "side_right"),
    (Flat7xJocCarrierRole::LeftRearSurround, "rear_left"),
    (Flat7xJocCarrierRole::RightRearSurround, "rear_right"),
];

const REQUIRED_BED_ROLES: [&str; 8] = [
    "front_left",
    "front_center",
    "front_right",
    "lfe",
    "side_left",
    "side_right",
    "rear_left",
    "rear_right",
];

/// Row in the admitted physical source or in the fixed-channel mixer's eight-bus output.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CarrierPcmRow {
    Source(PhysicalHostIndex),
    Rendered(PhysicalHostIndex),
}

impl CarrierPcmRow {
    /// Row slot in its own source or rendered bus set.
    pub const fn physical_host(self) -> PhysicalHostIndex {
        match self {
            Self::Source(row) | Self::Rendered(row) => row,
        }
    }

    pub const fn is_rendered(self) -> bool {
        matches!(self, Self::Rendered(_))
    }
}

/// Compatibility name for the physical row returned by the ADM role-map entry.
pub type AdmPcmRow = CarrierPcmRow;

/// I0's AC-3 core carrier order, independent of ADM row and D0 chanmap location types.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xI0CarrierRole {
    Left,
    Center,
    Right,
    LeftSurround,
    RightSurround,
    LowFrequencyEffects,
}

/// Semantic source role for one D0 coded channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xD0SourceRole {
    LeftSurround,
    RightSurround,
    LeftRearSurround,
    RightRearSurround,
    TopFrontLeft,
    TopFrontRight,
}

/// One enabled D0 `chanmap` location, indexed in ETSI's MSB-first table order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xD0ChannelMapLocation {
    LeftSurround,
    RightSurround,
    LeftRearRightRearPair,
    TopFrontPair,
}

impl Flat7xD0ChannelMapLocation {
    pub const fn msb_index(self) -> u8 {
        match self {
            Self::LeftSurround => 3,
            Self::RightSurround => 4,
            Self::LeftRearRightRearPair => 6,
            Self::TopFrontPair => 11,
        }
    }

    const fn numeric_mask(self) -> u16 {
        1_u16 << (15 - self.msb_index())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xI0RowBinding {
    role: Flat7xI0CarrierRole,
    row: AdmPcmRow,
}

impl Flat7xI0RowBinding {
    pub const fn role(self) -> Flat7xI0CarrierRole {
        self.role
    }

    pub const fn row(self) -> AdmPcmRow {
        self.row
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xD0ChannelSource {
    Single {
        role: Flat7xD0SourceRole,
        row: AdmPcmRow,
    },
    StereoPair {
        left_role: Flat7xD0SourceRole,
        left_row: AdmPcmRow,
        right_role: Flat7xD0SourceRole,
        right_row: AdmPcmRow,
    },
}

impl Flat7xD0ChannelSource {
    pub const fn single_row(self) -> Option<AdmPcmRow> {
        match self {
            Self::Single { row, .. } => Some(row),
            Self::StereoPair { .. } => None,
        }
    }

    pub const fn pair_rows(self) -> Option<(AdmPcmRow, AdmPcmRow)> {
        match self {
            Self::Single { .. } => None,
            Self::StereoPair {
                left_row,
                right_row,
                ..
            } => Some((left_row, right_row)),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xD0RowBinding {
    location: Flat7xD0ChannelMapLocation,
    source: Flat7xD0ChannelSource,
}

impl Flat7xD0RowBinding {
    pub const fn location(self) -> Flat7xD0ChannelMapLocation {
        self.location
    }

    pub const fn source(self) -> Flat7xD0ChannelSource {
        self.source
    }
}

/// I0 PCM row view in AC-3 core order `[L, C, R, Ls, Rs, LFE]`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xI0PcmRows<'a> {
    rows: [&'a [u32]; 6],
}

impl<'a> Flat7xI0PcmRows<'a> {
    pub const fn rows(self) -> [&'a [u32]; 6] {
        self.rows
    }
}

/// D0 PCM row view in enabled E-AC-3 `chanmap` order `[Ls, Rs, Lrs, Rrs]`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xD0PcmRows<'a> {
    rows: [&'a [u32]; 4],
}

impl<'a> Flat7xD0PcmRows<'a> {
    pub const fn rows(self) -> [&'a [u32]; 4] {
        self.rows
    }
}

/// Semantic order for the seven JOC reconstruction carrier inputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xJocCarrierRole {
    Left,
    Right,
    Center,
    LeftSurround,
    RightSurround,
    LeftRearSurround,
    RightRearSurround,
    TopFrontLeft,
    TopFrontRight,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xJocCarrierRowBinding {
    role: Flat7xJocCarrierRole,
    row: AdmPcmRow,
}

impl Flat7xJocCarrierRowBinding {
    pub const fn role(self) -> Flat7xJocCarrierRole {
        self.role
    }

    pub const fn row(self) -> AdmPcmRow {
        self.row
    }
}

/// Borrowed ADM PCM rows in JOC target order `[L, R, C, Ls, Rs, Lrs, Rrs]`.
///
/// The physical rows come from the admitted source role map. LFE and top-side rows remain outside
/// this seven-row view; I0 and D0 keep their own coded-row views. The current role-map policy is
/// still provisional.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SevenCarrierPcmInput<'a> {
    rows_in_target_order: [&'a [u32]; 7],
    role_bindings: [Flat7xJocCarrierRowBinding; 7],
}

impl<'a> SevenCarrierPcmInput<'a> {
    pub const fn rows_in_target_order(self) -> [&'a [u32]; 7] {
        self.rows_in_target_order
    }

    pub const fn role_bindings(&self) -> &[Flat7xJocCarrierRowBinding; 7] {
        &self.role_bindings
    }

    pub const fn row(self, role: Flat7xJocCarrierRole) -> &'a [u32] {
        let mut index = 0;
        while index < self.role_bindings.len() {
            if self.role_bindings[index].role as u8 == role as u8 {
                return self.rows_in_target_order[index];
            }
            index += 1;
        }
        &[]
    }
}

/// Borrowed source PCM projection after applying the provisional profile-specific role map.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flat7xProvisionalSourcePcmView<'a> {
    physical_row_count: u16,
    i0: Flat7xI0PcmRows<'a>,
    d0: Flat7xD0PcmRows<'a>,
    seven_carriers: SevenCarrierPcmInput<'a>,
}

impl<'a> Flat7xProvisionalSourcePcmView<'a> {
    pub const fn physical_row_count(self) -> u16 {
        self.physical_row_count
    }

    pub const fn i0(self) -> Flat7xI0PcmRows<'a> {
        self.i0
    }

    pub const fn d0(self) -> Flat7xD0PcmRows<'a> {
        self.d0
    }

    /// Returns independently selected ADM role rows in JOC target order.
    pub const fn seven_carrier_input(self) -> SevenCarrierPcmInput<'a> {
        self.seven_carriers
    }

    pub const fn provisional(self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flat7xSourceRoleMapError {
    UnsupportedTarget,
    UnsupportedPhysicalRowCount { actual: u16 },
    PhysicalHostOutOfRange { row: u8, physical_rows: u16 },
    PhysicalPcmRowCountMismatch { expected: u16, actual: usize },
    PhysicalPcmSampleCountMismatch { row: usize, actual: usize },
    PcmSampleOutOfRange { row: usize },
    DuplicateBedRole(&'static str),
    ControlRowMismatch,
    MissingBedRole(&'static str),
    D0ChannelMapMismatch { actual: u16 },
    D0ChannelMapLocationMismatch,
}

/// Immutable source-row projection with an explicit, replaceable provisional assumption.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flat7xProvisionalSourceRoleMap {
    fixed_input_order: Option<(ChannelLayout, Vec<SpeakerRole>)>,
    physical_row_count: u16,
    i0_rows: [Flat7xI0RowBinding; 6],
    d0_rows: [Flat7xD0RowBinding; 3],
    joc_carrier_rows: [Flat7xJocCarrierRowBinding; 7],
    d0_channel_map: DependentChannelMap,
}

impl Flat7xProvisionalSourceRoleMap {
    pub const fn physical_row_count(&self) -> u16 {
        self.physical_row_count
    }

    pub const fn i0_rows(&self) -> &[Flat7xI0RowBinding; 6] {
        &self.i0_rows
    }

    pub const fn d0_rows(&self) -> &[Flat7xD0RowBinding; 3] {
        &self.d0_rows
    }

    pub const fn joc_carrier_rows(&self) -> &[Flat7xJocCarrierRowBinding; 7] {
        &self.joc_carrier_rows
    }

    pub const fn d0_channel_map(&self) -> DependentChannelMap {
        self.d0_channel_map
    }

    pub const fn is_provisional(&self) -> bool {
        true
    }

    pub const fn assumption_id(&self) -> &'static str {
        if self.fixed_input_order.is_some() {
            "fixed-speaker-pcm-rendered-carriers-v1"
        } else {
            "flat7x-bed-role-carrier-order-v1"
        }
    }
}

/// Local Flat7x encoder mix. The fullband rows feed both the codec and the JOC fit.
#[derive(Clone)]
pub struct Flat7xSceneMix {
    map: Flat7xProvisionalSourceRoleMap,
    carriers: [Vec<u32>; 7],
    core_surrounds: [Vec<u32>; 2],
    lfe: Vec<u32>,
    aligned_core: Option<[Vec<u32>; 6]>,
    fit_carriers: Option<[Vec<u32>; 7]>,
}

impl Flat7xSceneMix {
    pub fn render(
        graph: &SelectedAdmGraph,
        pcm: &[Vec<u32>],
        controls: &[NormalControlRow],
        previous: Option<&[NormalControlRow]>,
    ) -> Result<Self, Flat7xSourceRoleMapError> {
        Self::render_for_layout(
            JocReconstructionLayout::Flat7x,
            graph,
            pcm,
            controls,
            previous,
        )
    }
    pub fn render_for_layout(
        layout: JocReconstructionLayout,
        graph: &SelectedAdmGraph,
        pcm: &[Vec<u32>],
        controls: &[NormalControlRow],
        previous: Option<&[NormalControlRow]>,
    ) -> Result<Self, Flat7xSourceRoleMapError> {
        let heights = layout.uses_height_pair();
        let map = build_flat7x_provisional_source_role_map(
            graph,
            Flat7xI0D0TargetPlan::for_layout(super::CodecRateProfile::Kbps1024, layout)
                .ok_or(Flat7xSourceRoleMapError::ControlRowMismatch)?,
        )?;
        let beds = project_flat7x_source_pcm_rows(&map, pcm)?;
        if controls.len() != pcm.len() || previous.is_some_and(|rows| rows.len() != pcm.len()) {
            return Err(Flat7xSourceRoleMapError::ControlRowMismatch);
        }
        let mut mix = beds
            .seven_carrier_input()
            .rows_in_target_order()
            .map(|row| row.iter().copied().map(f32::from_bits).collect::<Vec<_>>());
        for track in graph.tracks() {
            let host = usize::from(track.physical_host().value());
            let (start, end) = match track.kind() {
                SelectedTrackKind::Object { .. } => {
                    let end = object_pan_for_layout(&controls[host], track.uid(), heights)?;
                    let start = match previous {
                        Some(rows) => object_pan_for_layout(&rows[host], track.uid(), heights)?,
                        None => end,
                    };
                    (start, end)
                }
                SelectedTrackKind::DirectSpeakersBed {
                    role: "top_side_left" | "top_side_right",
                    ..
                } if heights => continue,
                SelectedTrackKind::DirectSpeakersBed {
                    role: "rear_left" | "rear_right",
                    ..
                } if heights => {
                    let mut gains = [0.; 7];
                    gains[if matches!(
                        track.kind(),
                        SelectedTrackKind::DirectSpeakersBed {
                            role: "rear_left",
                            ..
                        }
                    ) {
                        3
                    } else {
                        4
                    }] = 1.;
                    (gains, gains)
                }
                SelectedTrackKind::DirectSpeakersBed {
                    role: "top_side_left",
                    ..
                } => {
                    let gains = [0., 0., 0., 1., 0., 0., 0.];
                    (gains, gains)
                }
                SelectedTrackKind::DirectSpeakersBed {
                    role: "top_side_right",
                    ..
                } => {
                    let gains = [0., 0., 0., 0., 1., 0., 0.];
                    (gains, gains)
                }
                SelectedTrackKind::DirectSpeakersBed { .. } => continue,
            };
            for ((lane, first), last) in mix.iter_mut().zip(start).zip(end) {
                if first == 0.0 && last == 0.0 {
                    continue;
                }
                let step = (last - first) / PCM_SAMPLES_PER_SOURCE as f32;
                for (i, (sum, &word)) in lane.iter_mut().zip(&pcm[host]).enumerate() {
                    *sum += f32::from_bits(word) * (first + (i + 1) as f32 * step);
                }
            }
        }
        Ok(Self::from_carriers(map, mix, beds.i0().rows()[5].to_vec()))
    }

    /// Renders the scene into the same I0/D0 and seven QMF buses as the ADM path.
    pub fn render_fixed_channels(
        layout: JocReconstructionLayout,
        scene: &ChannelScene,
        pcm: &[Vec<u32>],
    ) -> Result<Self, Flat7xSourceRoleMapError> {
        let target = Flat7xI0D0TargetPlan::for_layout(super::CodecRateProfile::Kbps1024, layout)
            .ok_or(Flat7xSourceRoleMapError::UnsupportedTarget)?;
        let map = build_fixed_channel_source_role_map(scene, target)?;
        if pcm.len() != scene.channels().len() {
            return Err(Flat7xSourceRoleMapError::PhysicalPcmRowCountMismatch {
                expected: map.physical_row_count,
                actual: pcm.len(),
            });
        }
        let mut mix = std::array::from_fn(|_| vec![0.0; PCM_SAMPLES_PER_SOURCE]);
        let mut lfe = None;
        // Sum in speaker order so a lane permutation preserves floating-point addition order.
        for speaker in SpeakerRole::ALL {
            let Some(host) = scene.order().iter().position(|&role| role == speaker) else {
                continue;
            };
            let row = &pcm[host];
            if row.len() != PCM_SAMPLES_PER_SOURCE {
                return Err(Flat7xSourceRoleMapError::PhysicalPcmSampleCountMismatch {
                    row: host,
                    actual: row.len(),
                });
            }
            if row
                .iter()
                .any(|&bits| !(-1.0..=1.0).contains(&f32::from_bits(bits)))
            {
                return Err(Flat7xSourceRoleMapError::PcmSampleOutOfRange { row: host });
            }
            let xyz = match scene.channels()[host].route() {
                ChannelRoute::DirectLfe => {
                    lfe = Some(row.clone());
                    continue;
                }
                ChannelRoute::Bed { xyz, .. } | ChannelRoute::StaticObject { xyz, .. } => xyz,
            };
            let gains = pan_at_position(xyz, layout.uses_height_pair())?;
            for (bus, gain) in mix.iter_mut().zip(gains) {
                if gain != 0.0 {
                    for (sum, &word) in bus.iter_mut().zip(row) {
                        *sum += f32::from_bits(word) * gain;
                    }
                }
            }
        }
        Ok(Self::from_carriers(
            map,
            mix,
            lfe.ok_or(Flat7xSourceRoleMapError::MissingBedRole("lfe"))?,
        ))
    }

    fn from_carriers(
        map: Flat7xProvisionalSourceRoleMap,
        mix: [Vec<f32>; 7],
        lfe: Vec<u32>,
    ) -> Self {
        let pcm_word = |x: f32| x.clamp(-1.0, 1.0).to_bits();
        let core_surrounds = std::array::from_fn(|side| {
            mix[3 + side]
                .iter()
                .zip(&mix[5 + side])
                .map(|(&side, &rear)| pcm_word(side + std::f32::consts::FRAC_1_SQRT_2 * rear))
                .collect()
        });
        Self {
            aligned_core: None,
            fit_carriers: None,
            lfe,
            carriers: mix.map(|lane| lane.into_iter().map(pcm_word).collect()),
            core_surrounds,
            map,
        }
    }

    #[must_use]
    pub fn silence(&self) -> Self {
        let mut silent = self.clone();
        for row in silent
            .carriers
            .iter_mut()
            .chain(&mut silent.core_surrounds)
            .chain(std::iter::once(&mut silent.lfe))
        {
            row.fill(0);
        }
        silent.aligned_core = None;
        silent.fit_carriers = None;
        silent
    }

    /// I0 analysis adds four 256-sample blocks more latency than the D0 MDCT.
    /// Normalize the external PCM scale before the I0 transform.
    pub fn align_analysis_windows(&mut self, following: &Self, second: &Self) {
        self.align_core_and_fit(following, second, false);
    }

    /// D0 only supplements the extra pair. The surviving I0 surrounds must
    /// contain the discrete Ls/Rs used by the seven-carrier coefficient fit.
    pub fn align_supplemental_pair_windows(&mut self, following: &Self, second: &Self) {
        self.align_core_and_fit(following, second, true);
    }

    fn align_core_and_fit(&mut self, following: &Self, second: &Self, supplemental_pair: bool) {
        const OFFSET_IN_FOLLOWING: usize = 34 * 64 - PCM_SAMPLES_PER_SOURCE;
        let mut current = self.pcm_view().i0().rows();
        let mut next = following.pcm_view().i0().rows();
        if supplemental_pair {
            current[3] = &self.carriers[3];
            current[4] = &self.carriers[4];
            next[3] = &following.carriers[3];
            next[4] = &following.carriers[4];
        }
        self.aligned_core = Some(std::array::from_fn(|lane| {
            current[lane][1024..]
                .iter()
                .chain(&next[lane][..1024])
                .map(|&word| (f32::from_bits(word) * 0.5).to_bits())
                .collect()
        }));
        // The spatial target window precedes the codec-aligned carrier window by
        // 34 QMF slots. Sample the same part of the programme on both sides of the fit.
        self.fit_carriers = Some(std::array::from_fn(|lane| {
            following.carriers[lane][OFFSET_IN_FOLLOWING..]
                .iter()
                .chain(&second.carriers[lane][..OFFSET_IN_FOLLOWING])
                .copied()
                .collect()
        }));
    }

    pub const fn role_map(&self) -> &Flat7xProvisionalSourceRoleMap {
        &self.map
    }

    pub fn pcm_view(&self) -> Flat7xProvisionalSourcePcmView<'_> {
        let [l, r, c, ls, rs, lb, rb] = self.carriers.each_ref().map(Vec::as_slice);
        let [left_surround, right_surround] = self.core_surrounds.each_ref().map(Vec::as_slice);
        Flat7xProvisionalSourcePcmView {
            physical_row_count: self.map.physical_row_count(),
            i0: Flat7xI0PcmRows {
                rows: self.aligned_core.as_ref().map_or(
                    [l, c, r, left_surround, right_surround, &self.lfe],
                    |rows| rows.each_ref().map(Vec::as_slice),
                ),
            },
            d0: Flat7xD0PcmRows {
                rows: [ls, rs, lb, rb],
            },
            seven_carriers: SevenCarrierPcmInput {
                rows_in_target_order: self
                    .fit_carriers
                    .as_ref()
                    .unwrap_or(&self.carriers)
                    .each_ref()
                    .map(Vec::as_slice),
                role_bindings: self.map.joc_carrier_rows,
            },
        }
    }
}

// Equal-power horizontal projection on the selected layout's front, side and rear lines.
// The vertical coordinate stays with the object metadata for reconstruction.
fn object_pan_for_layout(
    row: &NormalControlRow,
    uid: &str,
    heights: bool,
) -> Result<[f32; 7], Flat7xSourceRoleMapError> {
    let NormalControlRow::Object13 {
        control, track_uid, ..
    } = row
    else {
        return Err(Flat7xSourceRoleMapError::ControlRowMismatch);
    };
    if track_uid != uid {
        return Err(Flat7xSourceRoleMapError::ControlRowMismatch);
    }
    if row.source_flags_view().mute_word() != 0 {
        return Ok([0.; 7]);
    }
    let words = control.words();
    pan_at_position([words[5], words[6], words[7]].map(f32::from_bits), heights)
}

fn pan_at_position(
    [x, y, z]: [f32; 3],
    heights: bool,
) -> Result<[f32; 7], Flat7xSourceRoleMapError> {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return Err(Flat7xSourceRoleMapError::ControlRowMismatch);
    }
    let front = (1.0 - 2.0 * y).max(0.0);
    let rear = (2.0 * y - 1.0).max(0.0);
    let side = 1.0 - front - rear;
    let left = (1.0 - 2.0 * x).max(0.0);
    let right = (2.0 * x - 1.0).max(0.0);
    if heights {
        if !z.is_finite() {
            return Err(Flat7xSourceRoleMapError::ControlRowMismatch);
        }
        let z = z.clamp(0.0, 1.0);
        let floor = 1.0 - z;
        return Ok([
            floor * front * left,
            floor * front * right,
            floor * front * (1.0 - left - right),
            floor * (side + rear) * (1.0 - x),
            floor * (side + rear) * x,
            z * (1.0 - x),
            z * x,
        ]
        .map(f32::sqrt));
    }
    Ok([
        front * left,
        front * right,
        front * (1.0 - left - right),
        side * (1.0 - x),
        side * x,
        rear * (1.0 - x),
        rear * x,
    ]
    .map(f32::sqrt))
}

/// Projects one callback's physical PCM rows through the profile-specific I0 and D0 bindings.
/// The function preserves the independent index domains and only returns borrowed row slices.
pub fn project_flat7x_source_pcm_rows<'a>(
    role_map: &Flat7xProvisionalSourceRoleMap,
    physical_pcm_rows: &'a [Vec<u32>],
) -> Result<Flat7xProvisionalSourcePcmView<'a>, Flat7xSourceRoleMapError> {
    if role_map.fixed_input_order.is_some() {
        return Err(Flat7xSourceRoleMapError::ControlRowMismatch);
    }
    if physical_pcm_rows.len() != usize::from(role_map.physical_row_count()) {
        return Err(Flat7xSourceRoleMapError::PhysicalPcmRowCountMismatch {
            expected: role_map.physical_row_count(),
            actual: physical_pcm_rows.len(),
        });
    }
    for (row, samples) in physical_pcm_rows.iter().enumerate() {
        if samples.len() != PCM_SAMPLES_PER_SOURCE {
            return Err(Flat7xSourceRoleMapError::PhysicalPcmSampleCountMismatch {
                row,
                actual: samples.len(),
            });
        }
    }

    let mut i0_rows = [&[][..]; 6];
    for (destination, binding) in i0_rows.iter_mut().zip(role_map.i0_rows) {
        *destination = physical_pcm_rows
            .get(usize::from(binding.row.physical_host().value()))
            .ok_or(Flat7xSourceRoleMapError::PhysicalHostOutOfRange {
                row: binding.row.physical_host().value(),
                physical_rows: role_map.physical_row_count(),
            })?;
    }

    let mut d0_rows = [&[][..]; 4];
    let mut next_d0_row = 0;
    for binding in role_map.d0_rows {
        let mut append = |row: AdmPcmRow| -> Result<(), Flat7xSourceRoleMapError> {
            let Some(destination) = d0_rows.get_mut(next_d0_row) else {
                return Err(Flat7xSourceRoleMapError::D0ChannelMapLocationMismatch);
            };
            *destination = physical_pcm_rows
                .get(usize::from(row.physical_host().value()))
                .ok_or(Flat7xSourceRoleMapError::PhysicalHostOutOfRange {
                    row: row.physical_host().value(),
                    physical_rows: role_map.physical_row_count(),
                })?;
            next_d0_row += 1;
            Ok(())
        };
        match binding.source {
            Flat7xD0ChannelSource::Single { row, .. } => append(row)?,
            Flat7xD0ChannelSource::StereoPair {
                left_row,
                right_row,
                ..
            } => {
                append(left_row)?;
                append(right_row)?;
            }
        }
    }
    if next_d0_row != d0_rows.len() {
        return Err(Flat7xSourceRoleMapError::D0ChannelMapLocationMismatch);
    }

    let mut seven_carrier_rows = [&[][..]; 7];
    for (destination, binding) in seven_carrier_rows.iter_mut().zip(role_map.joc_carrier_rows) {
        *destination = physical_pcm_rows
            .get(usize::from(binding.row.physical_host().value()))
            .ok_or(Flat7xSourceRoleMapError::PhysicalHostOutOfRange {
                row: binding.row.physical_host().value(),
                physical_rows: role_map.physical_row_count,
            })?;
    }

    Ok(Flat7xProvisionalSourcePcmView {
        physical_row_count: role_map.physical_row_count(),
        i0: Flat7xI0PcmRows { rows: i0_rows },
        d0: Flat7xD0PcmRows { rows: d0_rows },
        seven_carriers: SevenCarrierPcmInput {
            rows_in_target_order: seven_carrier_rows,
            role_bindings: role_map.joc_carrier_rows,
        },
    })
}

/// Builds the current selected-profile row map without conflating PCM rows, coded roles, or
/// `chanmap` bit locations. The relationship from ADM DirectSpeakers rows to I0/D0 roles remains
/// explicitly provisional and replaceable.
pub fn build_flat7x_provisional_source_role_map(
    graph: &SelectedAdmGraph,
    target: Flat7xI0D0TargetPlan,
) -> Result<Flat7xProvisionalSourceRoleMap, Flat7xSourceRoleMapError> {
    if !target.is_supported() {
        return Err(Flat7xSourceRoleMapError::UnsupportedTarget);
    }

    let physical_row_count = u16::try_from(graph.tracks().len())
        .map_err(|_| Flat7xSourceRoleMapError::UnsupportedPhysicalRowCount { actual: u16::MAX })?;
    crate::source_axis::SelectedSourceRowDimensions::for_physical_rows(physical_row_count)
        .map_err(|_| Flat7xSourceRoleMapError::UnsupportedPhysicalRowCount {
            actual: physical_row_count,
        })?;

    let channel_map = target
        .d0()
        .channel_map()
        .ok_or(Flat7xSourceRoleMapError::D0ChannelMapMismatch { actual: 0 })?;
    if !matches!(channel_map.value(), D0_TARGET_CHANNEL_MAP | 0x1810) {
        return Err(Flat7xSourceRoleMapError::D0ChannelMapMismatch {
            actual: channel_map.value(),
        });
    }

    let heights = target.reconstruction_layout().uses_height_pair();
    let mut role_rows = JOC_CARRIER_ROLE_ROWS;
    let mut required = REQUIRED_BED_ROLES;
    if heights {
        role_rows[5] = (Flat7xJocCarrierRole::TopFrontLeft, "top_side_left");
        role_rows[6] = (Flat7xJocCarrierRole::TopFrontRight, "top_side_right");
        required[6] = "top_side_left";
        required[7] = "top_side_right";
    }
    let mut rows_by_role = BTreeMap::new();
    for track in graph.tracks() {
        let SelectedTrackKind::DirectSpeakersBed { role, .. } = track.kind() else {
            continue;
        };
        if !required.contains(&role) {
            continue;
        }
        let row = CarrierPcmRow::Source(track.physical_host());
        if u16::from(row.physical_host().value()) >= physical_row_count {
            return Err(Flat7xSourceRoleMapError::PhysicalHostOutOfRange {
                row: row.physical_host().value(),
                physical_rows: physical_row_count,
            });
        }
        if rows_by_role.insert(role, row).is_some() {
            return Err(Flat7xSourceRoleMapError::DuplicateBedRole(role));
        }
    }

    for role in required {
        if !rows_by_role.contains_key(role) {
            return Err(Flat7xSourceRoleMapError::MissingBedRole(role));
        }
    }

    assemble_source_role_map(
        physical_row_count,
        None,
        channel_map,
        heights,
        &rows_by_role,
        required,
        role_rows,
    )
}

/// Binds rendered buses to codec and QMF roles while retaining the actual source layout and order.
pub fn build_fixed_channel_source_role_map(
    scene: &ChannelScene,
    target: Flat7xI0D0TargetPlan,
) -> Result<Flat7xProvisionalSourceRoleMap, Flat7xSourceRoleMapError> {
    if !target.is_supported() {
        return Err(Flat7xSourceRoleMapError::UnsupportedTarget);
    }
    let channel_map = target
        .d0()
        .channel_map()
        .ok_or(Flat7xSourceRoleMapError::D0ChannelMapMismatch { actual: 0 })?;
    let heights = target.reconstruction_layout().uses_height_pair();
    let mut role_rows = JOC_CARRIER_ROLE_ROWS;
    let mut required = REQUIRED_BED_ROLES;
    if heights {
        role_rows[5] = (Flat7xJocCarrierRole::TopFrontLeft, "top_front_left");
        role_rows[6] = (Flat7xJocCarrierRole::TopFrontRight, "top_front_right");
        required[6] = "top_front_left";
        required[7] = "top_front_right";
    }
    // Rendered role indices refer to this eight-bus mixer, independent of physical host order.
    let rows = required
        .into_iter()
        .zip(0u8..)
        .map(|(role, slot)| {
            (
                role,
                CarrierPcmRow::Rendered(PhysicalHostIndex::from_slot(slot)),
            )
        })
        .collect();
    let input_count = u16::try_from(scene.order().len())
        .map_err(|_| Flat7xSourceRoleMapError::UnsupportedTarget)?;
    assemble_source_role_map(
        input_count,
        Some((scene.layout(), scene.order().to_vec())),
        channel_map,
        heights,
        &rows,
        required,
        role_rows,
    )
}

fn assemble_source_role_map(
    physical_row_count: u16,
    fixed_input_order: Option<(ChannelLayout, Vec<SpeakerRole>)>,
    channel_map: DependentChannelMap,
    heights: bool,
    rows_by_role: &BTreeMap<&str, CarrierPcmRow>,
    required: [&str; 8],
    role_rows: [(Flat7xJocCarrierRole, &str); 7],
) -> Result<Flat7xProvisionalSourceRoleMap, Flat7xSourceRoleMapError> {
    let i0_rows = I0_ROLE_ROWS.map(|(role, speaker_role)| Flat7xI0RowBinding {
        role,
        row: rows_by_role[speaker_role],
    });
    let joc_carrier_rows = role_rows.map(|(role, speaker_role)| Flat7xJocCarrierRowBinding {
        role,
        row: rows_by_role[speaker_role],
    });

    // ETSI TS 102 366 V1.4.1 Table E.1.4 defines chanmap locations 3 and 4 as the
    // individual surround channels and location 6 as the Lrs/Rrs pair.
    let d0_rows = [
        Flat7xD0RowBinding {
            location: Flat7xD0ChannelMapLocation::LeftSurround,
            source: Flat7xD0ChannelSource::Single {
                role: Flat7xD0SourceRole::LeftSurround,
                row: rows_by_role["side_left"],
            },
        },
        Flat7xD0RowBinding {
            location: Flat7xD0ChannelMapLocation::RightSurround,
            source: Flat7xD0ChannelSource::Single {
                role: Flat7xD0SourceRole::RightSurround,
                row: rows_by_role["side_right"],
            },
        },
        Flat7xD0RowBinding {
            location: if heights {
                Flat7xD0ChannelMapLocation::TopFrontPair
            } else {
                Flat7xD0ChannelMapLocation::LeftRearRightRearPair
            },
            source: Flat7xD0ChannelSource::StereoPair {
                left_role: if heights {
                    Flat7xD0SourceRole::TopFrontLeft
                } else {
                    Flat7xD0SourceRole::LeftRearSurround
                },
                left_row: rows_by_role[required[6]],
                right_role: if heights {
                    Flat7xD0SourceRole::TopFrontRight
                } else {
                    Flat7xD0SourceRole::RightRearSurround
                },
                right_row: rows_by_role[required[7]],
            },
        },
    ];
    let actual_map = d0_rows
        .iter()
        .fold(0_u16, |map, entry| map | entry.location.numeric_mask());
    if actual_map != channel_map.value()
        || d0_rows.map(|entry| entry.location.msb_index()) != channel_map.msb_indexed_set_bits()
    {
        return Err(Flat7xSourceRoleMapError::D0ChannelMapLocationMismatch);
    }

    Ok(Flat7xProvisionalSourceRoleMap {
        fixed_input_order,
        physical_row_count,
        i0_rows,
        d0_rows,
        joc_carrier_rows,
        d0_channel_map: channel_map,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::selected_adm_graph::parse_selected_adm_graph;

    const AXML: &[u8] =
        include_bytes!("../../tests/fixtures/selected_adm_graph/source_metadata.xml");
    const CHNA: &[u8] =
        include_bytes!("../../tests/fixtures/selected_adm_graph/source_track_associations.bin");

    #[test]
    fn fixed_channel_seven_carriers_preserve_speaker_order_and_direct_lfe() {
        use crate::frontend::channel_scene::SpeakerRole::*;
        let output_layouts = [
            JocReconstructionLayout::Flat7x,
            JocReconstructionLayout::FivePointOnePlusHeight,
            JocReconstructionLayout::HeightPairWithPhase,
        ];
        for layout in ChannelLayout::ALL {
            let scene = ChannelScene::new(layout, layout.speakers()).unwrap();
            let mut reversed = layout.speakers().to_vec();
            reversed.reverse();
            let swapped = ChannelScene::new(layout, &reversed).unwrap();
            let mut pcm = vec![vec![0; PCM_SAMPLES_PER_SOURCE]; scene.order().len()];
            for (slot, row) in pcm.iter_mut().enumerate() {
                row[slot] = 0.75f32.to_bits();
                row[64] = (0.1 / (slot + 1) as f32).to_bits();
            }
            let reordered = pcm.iter().rev().cloned().collect::<Vec<_>>();
            for output in output_layouts {
                let mix = Flat7xSceneMix::render_fixed_channels(output, &scene, &pcm).unwrap();
                let other =
                    Flat7xSceneMix::render_fixed_channels(output, &swapped, &reordered).unwrap();
                let view = mix.pcm_view();
                let bus = view.seven_carrier_input();
                let rows = bus.rows_in_target_order();
                assert_eq!(
                    rows,
                    other
                        .pcm_view()
                        .seven_carrier_input()
                        .rows_in_target_order()
                );
                assert_eq!(view.d0().rows(), other.pcm_view().d0().rows());
                assert_eq!(view.i0().rows(), other.pcm_view().i0().rows());
                assert_ne!(mix.role_map(), other.role_map());
                assert!(project_flat7x_source_pcm_rows(mix.role_map(), &pcm).is_err());
                assert!(bus.role_bindings().iter().all(|b| b.row().is_rendered()));
                assert_eq!(
                    bus.role_bindings()[5].role(),
                    if output.uses_height_pair() {
                        Flat7xJocCarrierRole::TopFrontLeft
                    } else {
                        Flat7xJocCarrierRole::LeftRearSurround
                    }
                );
                let idx = |role| scene.order().iter().position(|s| *s == role);
                let lfe = idx(Lfe).unwrap();
                assert_eq!(view.i0().rows()[5], &pcm[lfe]);
                assert!(rows.iter().all(|row| row[lfe] == 0));
                assert_eq!(rows[2][idx(FrontCenter).unwrap()], 0.75f32.to_bits());
                if let Some(rear) = idx(BackLeft) {
                    assert_eq!(
                        rows[if output.uses_height_pair() { 3 } else { 5 }][rear],
                        0.75f32.to_bits()
                    );
                }
                if let Some(top) = idx(TopMiddleLeft) {
                    assert_eq!(
                        rows[if output.uses_height_pair() { 5 } else { 3 }][top],
                        0.75f32.to_bits()
                    );
                }
                if let Some(wide) = idx(WideLeft) {
                    assert!(f32::from_bits(rows[0][wide]) > 0.0);
                    assert!(f32::from_bits(rows[3][wide]) > 0.0);
                }
            }
        }
    }

    // The 36-row case is a fixture-derived CHNA prefix used to exercise the profile shape gate;
    // it is not presented as an independently captured 36-row ADM resource.
    fn graph_with_track_prefix(track_count: usize) -> SelectedAdmGraph {
        const CHNA_HEADER_BYTES: usize = 4;
        const CHNA_ENTRY_BYTES: usize = 40;
        let end = CHNA_HEADER_BYTES + track_count * CHNA_ENTRY_BYTES;
        let mut chna = CHNA[..end].to_vec();
        let count = u16::try_from(track_count).unwrap().to_le_bytes();
        chna[..2].copy_from_slice(&count);
        chna[2..4].copy_from_slice(&count);
        parse_selected_adm_graph(AXML, &chna).unwrap()
    }

    #[test]
    fn selected_graph_roles_produce_separate_i0_d0_row_and_chanmap_domains() {
        let graph = graph_with_track_prefix(38);
        let target = Flat7xI0D0TargetPlan::approved_contract();
        let map = build_flat7x_provisional_source_role_map(&graph, target).unwrap();

        assert_eq!(map.physical_row_count(), 38);
        assert!(map.is_provisional());
        assert_eq!(map.d0_channel_map().value(), D0_TARGET_CHANNEL_MAP);
        assert_eq!(
            map.i0_rows().map(Flat7xI0RowBinding::role),
            [
                Flat7xI0CarrierRole::Left,
                Flat7xI0CarrierRole::Center,
                Flat7xI0CarrierRole::Right,
                Flat7xI0CarrierRole::LeftSurround,
                Flat7xI0CarrierRole::RightSurround,
                Flat7xI0CarrierRole::LowFrequencyEffects,
            ]
        );
        assert_eq!(
            map.d0_rows().map(|binding| binding.location().msb_index()),
            [3, 4, 6]
        );

        let row_for_role = |role: &str| {
            graph
                .tracks()
                .iter()
                .find_map(|track| match track.kind() {
                    SelectedTrackKind::DirectSpeakersBed { role: bed_role, .. }
                        if bed_role == role =>
                    {
                        Some(CarrierPcmRow::Source(track.physical_host()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(map.i0_rows()[0].row(), row_for_role("front_left"));
        assert_eq!(map.i0_rows()[5].row(), row_for_role("lfe"));
        assert_eq!(
            map.d0_rows()[0].source(),
            Flat7xD0ChannelSource::Single {
                role: Flat7xD0SourceRole::LeftSurround,
                row: row_for_role("side_left"),
            }
        );
        assert_eq!(
            map.d0_rows()[2].source(),
            Flat7xD0ChannelSource::StereoPair {
                left_role: Flat7xD0SourceRole::LeftRearSurround,
                left_row: row_for_role("rear_left"),
                right_role: Flat7xD0SourceRole::RightRearSurround,
                right_row: row_for_role("rear_right"),
            }
        );

        let physical_rows = (0..38)
            .map(|row| vec![u32::try_from(row).unwrap(); PCM_SAMPLES_PER_SOURCE])
            .collect::<Vec<_>>();
        let pcm_view = project_flat7x_source_pcm_rows(&map, &physical_rows).unwrap();
        assert_eq!(pcm_view.physical_row_count(), 38);
        assert!(pcm_view.provisional());
        assert_eq!(
            pcm_view.i0().rows().map(|row| row[0]),
            map.i0_rows()
                .map(|binding| u32::from(binding.row().physical_host().value()))
        );
        assert_eq!(
            pcm_view.d0().rows().map(|row| row[0]),
            [
                u32::from(
                    map.d0_rows()[0]
                        .source()
                        .single_row()
                        .unwrap()
                        .physical_host()
                        .value()
                ),
                u32::from(
                    map.d0_rows()[1]
                        .source()
                        .single_row()
                        .unwrap()
                        .physical_host()
                        .value()
                ),
                u32::from(
                    map.d0_rows()[2]
                        .source()
                        .pair_rows()
                        .unwrap()
                        .0
                        .physical_host()
                        .value()
                ),
                u32::from(
                    map.d0_rows()[2]
                        .source()
                        .pair_rows()
                        .unwrap()
                        .1
                        .physical_host()
                        .value()
                ),
            ]
        );
        assert_eq!(
            pcm_view
                .seven_carrier_input()
                .rows_in_target_order()
                .map(|row| row[0]),
            [0, 1, 2, 4, 5, 6, 7]
        );
        assert_eq!(
            pcm_view
                .seven_carrier_input()
                .row(Flat7xJocCarrierRole::LeftRearSurround)[0],
            6
        );
        assert_eq!(pcm_view.i0().rows()[5][0], 3);

        let one_hot_physical_rows = (0..38)
            .map(|row| {
                let marker = if row < 10 { 1_u32 << row } else { 0 };
                vec![marker; PCM_SAMPLES_PER_SOURCE]
            })
            .collect::<Vec<_>>();
        let one_hot_view = project_flat7x_source_pcm_rows(&map, &one_hot_physical_rows).unwrap();
        assert_eq!(
            map.joc_carrier_rows()
                .map(|binding| binding.row().physical_host().value()),
            [0, 1, 2, 4, 5, 6, 7]
        );
        assert_eq!(
            one_hot_view
                .seven_carrier_input()
                .rows_in_target_order()
                .map(|row| row[0]),
            [1, 2, 4, 16, 32, 64, 128]
        );
        assert_eq!(
            one_hot_view.i0().rows().map(|row| row[0]),
            [1, 4, 2, 16, 32, 8]
        );
        assert_eq!(
            one_hot_view.d0().rows().map(|row| row[0]),
            [16, 32, 64, 128]
        );
    }

    #[test]
    fn height_pair_routes_distinct_adm_top_rows_to_both_joc_and_d0() {
        let graph = graph_with_track_prefix(10);
        let target = Flat7xI0D0TargetPlan::for_layout(
            crate::profile::CodecRateProfile::Kbps1024,
            JocReconstructionLayout::FivePointOnePlusHeight,
        )
        .unwrap();
        let map = build_flat7x_provisional_source_role_map(&graph, target).unwrap();
        assert_eq!(map.d0_channel_map().value(), 0x1810);
        let pcm: Vec<_> = (0..10)
            .map(|row| vec![1u32 << row; PCM_SAMPLES_PER_SOURCE])
            .collect();
        let view = project_flat7x_source_pcm_rows(&map, &pcm).unwrap();
        assert_eq!(view.d0().rows().map(|r| r[0]), [16, 32, 256, 512]);
        assert_eq!(
            view.seven_carrier_input()
                .rows_in_target_order()
                .map(|r| r[0]),
            [1, 2, 4, 16, 32, 256, 512]
        );
        assert_eq!(
            view.seven_carrier_input()
                .row(Flat7xJocCarrierRole::LeftRearSurround)
                .len(),
            0
        );
    }

    #[test]
    fn supported_track_counts_use_the_same_semantic_row_bindings() {
        for count in [10_u16, 22, 36, 38] {
            let graph = graph_with_track_prefix(usize::from(count));
            let target = Flat7xI0D0TargetPlan::approved_contract();
            let map = build_flat7x_provisional_source_role_map(&graph, target).unwrap();

            assert_eq!(map.physical_row_count(), count);
            assert_eq!(map.d0_channel_map().value(), D0_TARGET_CHANNEL_MAP);
            let physical_rows = (0..count)
                .map(|row| vec![u32::from(row); PCM_SAMPLES_PER_SOURCE])
                .collect::<Vec<_>>();
            let pcm_view = project_flat7x_source_pcm_rows(&map, &physical_rows).unwrap();
            assert_eq!(pcm_view.physical_row_count(), count);
            let Flat7xD0ChannelSource::Single { row, .. } = map.d0_rows()[0].source() else {
                panic!("D0 chanmap location 3 is a single surround channel");
            };
            assert_eq!(map.i0_rows()[3].row(), row);
            assert_eq!(
                pcm_view.i0().rows()[3],
                physical_rows[usize::from(row.physical_host().value())]
            );
        }
    }

    #[test]
    fn d0_pcm_view_contains_only_the_four_target_chanmap_channels() {
        let d0_values = [[20_u32; 3], [21_u32; 3], [22_u32; 3], [23_u32; 3]];
        let d0 = Flat7xD0PcmRows {
            rows: [&d0_values[0], &d0_values[1], &d0_values[2], &d0_values[3]],
        };

        assert_eq!(d0.rows().map(|row| row[0]), [20, 21, 22, 23]);
        assert_eq!(d0.rows().len(), 4);
    }
}
