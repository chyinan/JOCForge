// pattern: Functional Core
//! Physical PCM channel order and fixed spatial routes for a declared speaker layout.

use crate::spatial::{
    bed_source_points::selected_bed_source_points,
    selected_p15_geometry::generate_selected_p15_geometry,
};
use std::{fmt, str::FromStr};

pub const CHANNEL_SCENE_SCHEMA: &str = "jocforge.channel-scene.v1";

/// Speaker labels describe the position of the physical input channel.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SpeakerRole {
    FrontLeft,
    FrontRight,
    FrontCenter,
    Lfe,
    SideLeft,
    SideRight,
    BackLeft,
    BackRight,
    WideLeft,
    WideRight,
    TopFrontLeft,
    TopFrontRight,
    TopMiddleLeft,
    TopMiddleRight,
    TopBackLeft,
    TopBackRight,
}

impl SpeakerRole {
    pub const ALL: [Self; 16] = [
        Self::FrontLeft,
        Self::FrontRight,
        Self::FrontCenter,
        Self::Lfe,
        Self::SideLeft,
        Self::SideRight,
        Self::BackLeft,
        Self::BackRight,
        Self::WideLeft,
        Self::WideRight,
        Self::TopFrontLeft,
        Self::TopFrontRight,
        Self::TopMiddleLeft,
        Self::TopMiddleRight,
        Self::TopBackLeft,
        Self::TopBackRight,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::FrontLeft => "FL",
            Self::FrontRight => "FR",
            Self::FrontCenter => "FC",
            Self::Lfe => "LFE",
            Self::SideLeft => "SL",
            Self::SideRight => "SR",
            Self::BackLeft => "BL",
            Self::BackRight => "BR",
            Self::WideLeft => "WL",
            Self::WideRight => "WR",
            Self::TopFrontLeft => "TFL",
            Self::TopFrontRight => "TFR",
            Self::TopMiddleLeft => "TML",
            Self::TopMiddleRight => "TMR",
            Self::TopBackLeft => "TBL",
            Self::TopBackRight => "TBR",
        }
    }
}

impl fmt::Display for SpeakerRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for SpeakerRole {
    type Err = ChannelSceneError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|item| item.label().eq_ignore_ascii_case(value.trim()))
            .ok_or_else(|| ChannelSceneError::UnknownSpeaker(value.to_owned()))
    }
}

/// Fixed speaker layout of the input PCM, independent of the coded JOC layout.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ChannelLayout {
    FiveOne,
    SevenOne,
    FiveOneTwo,
    FiveOneFour,
    SevenOneTwo,
    SevenOneFour,
    SevenOneSix,
    NineOneFour,
    NineOneSix,
}

impl ChannelLayout {
    pub const ALL: [Self; 9] = [
        Self::FiveOne,
        Self::SevenOne,
        Self::FiveOneTwo,
        Self::FiveOneFour,
        Self::SevenOneTwo,
        Self::SevenOneFour,
        Self::SevenOneSix,
        Self::NineOneFour,
        Self::NineOneSix,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::FiveOne => "5.1",
            Self::SevenOne => "7.1",
            Self::FiveOneTwo => "5.1.2",
            Self::FiveOneFour => "5.1.4",
            Self::SevenOneTwo => "7.1.2",
            Self::SevenOneFour => "7.1.4",
            Self::SevenOneSix => "7.1.6",
            Self::NineOneFour => "9.1.4",
            Self::NineOneSix => "9.1.6",
        }
    }
}

impl fmt::Display for ChannelLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for ChannelLayout {
    type Err = ChannelSceneError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|item| item.label().eq_ignore_ascii_case(value.trim()))
            .ok_or_else(|| ChannelSceneError::UnknownLayout(value.to_owned()))
    }
}

impl ChannelLayout {
    /// Canonical PCM order when the caller chooses this layout's order.
    pub fn speakers(self) -> &'static [SpeakerRole] {
        use SpeakerRole::{
            BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight, Lfe, SideLeft, SideRight,
            TopBackLeft, TopBackRight, TopFrontLeft, TopFrontRight, TopMiddleLeft, TopMiddleRight,
            WideLeft, WideRight,
        };
        match self {
            Self::FiveOne => &[FrontLeft, FrontRight, FrontCenter, Lfe, SideLeft, SideRight],
            Self::SevenOne => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
            ],
            Self::FiveOneTwo => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                TopMiddleLeft,
                TopMiddleRight,
            ],
            Self::FiveOneFour => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                TopFrontLeft,
                TopFrontRight,
                TopBackLeft,
                TopBackRight,
            ],
            Self::SevenOneTwo => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
                TopMiddleLeft,
                TopMiddleRight,
            ],
            Self::SevenOneFour => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
                TopFrontLeft,
                TopFrontRight,
                TopBackLeft,
                TopBackRight,
            ],
            Self::SevenOneSix => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
                TopFrontLeft,
                TopFrontRight,
                TopMiddleLeft,
                TopMiddleRight,
                TopBackLeft,
                TopBackRight,
            ],
            Self::NineOneFour => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
                WideLeft,
                WideRight,
                TopFrontLeft,
                TopFrontRight,
                TopBackLeft,
                TopBackRight,
            ],
            Self::NineOneSix => &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
                WideLeft,
                WideRight,
                TopFrontLeft,
                TopFrontRight,
                TopMiddleLeft,
                TopMiddleRight,
                TopBackLeft,
                TopBackRight,
            ],
        }
    }
}

impl SpeakerRole {
    /// Identity of the established P15 spatial target, independent of physical order.
    pub fn target_slot(self) -> Option<usize> {
        use SpeakerRole::{
            BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight, Lfe, SideLeft, SideRight,
            TopBackLeft, TopBackRight, TopFrontLeft, TopFrontRight, TopMiddleLeft, TopMiddleRight,
            WideLeft, WideRight,
        };
        Some(match self {
            FrontLeft => 0,
            FrontRight => 1,
            FrontCenter => 2,
            Lfe => return None,
            SideLeft => 3,
            SideRight => 4,
            BackLeft => 5,
            BackRight => 6,
            WideLeft => 7,
            WideRight => 8,
            TopFrontLeft => 9,
            TopFrontRight => 10,
            TopMiddleLeft => 11,
            TopMiddleRight => 12,
            TopBackLeft => 13,
            TopBackRight => 14,
        })
    }

    fn bed_id(self) -> Option<u8> {
        use SpeakerRole::{
            BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight, Lfe, SideLeft, SideRight,
            TopMiddleLeft, TopMiddleRight,
        };
        Some(match self {
            FrontLeft => 0,
            FrontRight => 1,
            FrontCenter => 2,
            Lfe => 3,
            SideLeft => 4,
            SideRight => 5,
            BackLeft => 6,
            BackRight => 7,
            TopMiddleLeft => 8,
            TopMiddleRight => 9,
            _ => return None,
        })
    }
}

/// A regular bed point, a separate LFE lane, or a unity-gain static object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChannelRoute {
    Bed { role_id: u8, xyz: [f32; 3] },
    DirectLfe,
    StaticObject { object_id: u8, xyz: [f32; 3] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneChannel {
    speaker: SpeakerRole,
    route: ChannelRoute,
}

impl SceneChannel {
    pub const fn speaker(self) -> SpeakerRole {
        self.speaker
    }

    pub const fn route(self) -> ChannelRoute {
        self.route
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChannelScene {
    layout: ChannelLayout,
    order: Vec<SpeakerRole>,
    channels: Vec<SceneChannel>,
}

impl ChannelScene {
    /// Binds each physical lane exactly once to its role and established spatial geometry.
    pub fn new(layout: ChannelLayout, order: &[SpeakerRole]) -> Result<Self, ChannelSceneError> {
        let canonical = layout.speakers();
        if order.len() != canonical.len() {
            return Err(ChannelSceneError::ChannelCount {
                expected: canonical.len(),
                actual: order.len(),
            });
        }
        // A five-channel floor can carry a rear pair in place of its side pair.
        let rear_pair = !canonical.contains(&SpeakerRole::BackLeft)
            && order.contains(&SpeakerRole::BackLeft)
            && order.contains(&SpeakerRole::BackRight);
        for (index, speaker) in order.iter().copied().enumerate() {
            if order[..index].contains(&speaker) {
                return Err(ChannelSceneError::DuplicateSpeaker(speaker));
            }
            let allowed = if rear_pair {
                match speaker {
                    SpeakerRole::SideLeft | SpeakerRole::SideRight => false,
                    SpeakerRole::BackLeft | SpeakerRole::BackRight => true,
                    _ => canonical.contains(&speaker),
                }
            } else {
                canonical.contains(&speaker)
            };
            if !allowed {
                return Err(ChannelSceneError::UnexpectedSpeaker { layout, speaker });
            }
        }

        let beds = selected_bed_source_points();
        let geometry = generate_selected_p15_geometry(0x159b, true)
            .map_err(|_| ChannelSceneError::Geometry)?;
        let channels = order
            .iter()
            .copied()
            .map(|speaker| {
                let route = match (speaker.bed_id(), speaker.target_slot()) {
                    (Some(3), None) => ChannelRoute::DirectLfe,
                    (Some(role_id), Some(_)) => {
                        let point = beds
                            .iter()
                            .find(|point| point.bed_id() == role_id)
                            .ok_or(ChannelSceneError::Geometry)?;
                        ChannelRoute::Bed {
                            role_id,
                            xyz: point.xyz_words().map(f32::from_bits),
                        }
                    }
                    (None, Some(slot)) => {
                        let point = geometry.points()[slot];
                        ChannelRoute::StaticObject {
                            object_id: point.source_layout_index(),
                            xyz: point.xyz_f32_bits().map(f32::from_bits),
                        }
                    }
                    _ => return Err(ChannelSceneError::Geometry),
                };
                Ok(SceneChannel { speaker, route })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            layout,
            order: order.to_vec(),
            channels,
        })
    }

    /// Every fixed speaker except the direct LFE needs its own coded object.
    pub fn validate_object_count(
        &self,
        count: crate::joc::JocObjectCount,
    ) -> Result<(), ChannelSceneError> {
        let required = self.channels.len() - 1;
        if required > count as usize {
            return Err(ChannelSceneError::ObjectBudget {
                layout: self.layout,
                required,
                available: count as usize,
            });
        }
        Ok(())
    }

    /// Physical lane to target slot. A reduced-count group receives at most one source,
    /// so its QMF sum and OAMD position both belong to that same speaker.
    pub(crate) fn coded_target_slots(
        &self,
        count: crate::joc::JocObjectCount,
    ) -> Result<Vec<Option<usize>>, ChannelSceneError> {
        self.validate_object_count(count)?;
        if count == crate::joc::JocObjectCount::Fifteen {
            return Ok(self.order.iter().map(|role| role.target_slot()).collect());
        }
        let mut assigned = vec![None; self.order.len()];
        let present = SpeakerRole::ALL
            .into_iter()
            .filter(|role| *role != SpeakerRole::Lfe && self.order.contains(role));
        for (object, role) in present.enumerate() {
            let host = self
                .order
                .iter()
                .position(|&speaker| speaker == role)
                .ok_or(ChannelSceneError::Geometry)?;
            assigned[host] = Some(count.source_slots(object).start);
        }
        Ok(assigned)
    }

    pub const fn layout(&self) -> ChannelLayout {
        self.layout
    }

    pub fn order(&self) -> &[SpeakerRole] {
        &self.order
    }

    /// Channels indexed by physical lane, including the dedicated LFE.
    pub fn channels(&self) -> &[SceneChannel] {
        &self.channels
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChannelSceneError {
    UnknownSpeaker(String),
    UnknownLayout(String),
    ChannelCount {
        expected: usize,
        actual: usize,
    },
    DuplicateSpeaker(SpeakerRole),
    UnexpectedSpeaker {
        layout: ChannelLayout,
        speaker: SpeakerRole,
    },
    ObjectBudget {
        layout: ChannelLayout,
        required: usize,
        available: usize,
    },
    Geometry,
}

impl fmt::Display for ChannelSceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSpeaker(value) => write!(f, "unknown PCM speaker {value:?}"),
            Self::UnknownLayout(value) => write!(f, "unsupported PCM channel layout {value:?}"),
            Self::ChannelCount { expected, actual } => {
                write!(f, "PCM layout requires {expected} channels, got {actual}")
            }
            Self::DuplicateSpeaker(speaker) => write!(f, "duplicate PCM speaker {speaker}"),
            Self::UnexpectedSpeaker { layout, speaker } => {
                write!(f, "unexpected PCM speaker {speaker} for layout {layout}")
            }
            Self::ObjectBudget {
                layout,
                required,
                available,
            } => write!(
                f,
                "fixed PCM layout {layout} requires {required} independent fullband objects, got {available}"
            ),
            Self::Geometry => f.write_str("fixed speaker geometry unavailable"),
        }
    }
}

impl std::error::Error for ChannelSceneError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_counts_never_combine_two_fixed_speakers_into_one_object() {
        use crate::joc::JocObjectCount;
        for layout in ChannelLayout::ALL {
            let original = ChannelScene::new(layout, layout.speakers()).unwrap();
            let reversed = ChannelScene::new(
                layout,
                &layout.speakers().iter().copied().rev().collect::<Vec<_>>(),
            )
            .unwrap();
            for count in [JocObjectCount::Eight, JocObjectCount::Twelve] {
                if layout.speakers().len() - 1 > count as usize {
                    assert!(matches!(
                        original.validate_object_count(count),
                        Err(ChannelSceneError::ObjectBudget { .. })
                    ));
                    continue;
                }
                let slots = original.coded_target_slots(count).unwrap();
                assert!(
                    slots
                        .iter()
                        .rev()
                        .copied()
                        .eq(reversed.coded_target_slots(count).unwrap())
                );
                assert_eq!(slots.iter().flatten().count(), layout.speakers().len() - 1);
                for group in 0..count as usize {
                    let members = slots
                        .iter()
                        .flatten()
                        .filter(|slot| count.source_slots(group).contains(slot))
                        .count();
                    assert!(members <= 1, "{layout} group {group} has {members} sources");
                }
            }
        }
    }

    #[test]
    fn all_layouts_bind_the_same_spatial_targets_after_reordering() {
        let sizes = [6, 8, 8, 10, 10, 12, 14, 14, 16];
        for (layout, size) in ChannelLayout::ALL.into_iter().zip(sizes) {
            let order = layout.speakers();
            assert_eq!(order.len(), size);
            assert_eq!(layout.label().parse(), Ok(layout));
            let original = ChannelScene::new(layout, order).unwrap();
            let reverse = order.iter().rev().copied().collect::<Vec<_>>();
            let shuffled = ChannelScene::new(layout, &reverse).unwrap();
            assert!(shuffled.channels().iter().rev().eq(original.channels()));
            assert_eq!(shuffled.order(), reverse);
            assert_eq!(
                original
                    .channels()
                    .iter()
                    .filter(|c| matches!(c.route(), ChannelRoute::DirectLfe))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn wide_and_height_sources_use_the_p15_points_and_stable_ids() {
        use SpeakerRole::*;
        let scene = ChannelScene::new(
            ChannelLayout::NineOneSix,
            ChannelLayout::NineOneSix.speakers(),
        )
        .unwrap();
        let point = |speaker| {
            scene
                .channels()
                .iter()
                .find(|c| c.speaker() == speaker)
                .unwrap()
                .route()
        };
        let high = 32767.0 / 32768.0;
        assert_eq!(
            point(WideLeft),
            ChannelRoute::StaticObject {
                object_id: 11,
                xyz: [0.0, 5285.0 / 32768.0, 0.0]
            }
        );
        assert_eq!(
            point(TopFrontRight),
            ChannelRoute::StaticObject {
                object_id: 14,
                xyz: [high, 0.0, high]
            }
        );
        assert_eq!(
            point(TopBackRight),
            ChannelRoute::StaticObject {
                object_id: 22,
                xyz: [high, high, high]
            }
        );
        assert_eq!(
            point(TopMiddleLeft),
            ChannelRoute::Bed {
                role_id: 8,
                xyz: [0.0, 0.5, 1.0]
            }
        );
    }

    #[test]
    fn rear_surrounds_require_a_complete_pair_and_retain_their_geometry() {
        use SpeakerRole::*;
        let mut order = ChannelLayout::FiveOneFour.speakers().to_vec();
        order[4] = BackLeft;
        assert!(ChannelScene::new(ChannelLayout::FiveOneFour, &order).is_err());
        order[5] = BackRight;
        let scene = ChannelScene::new(ChannelLayout::FiveOneFour, &order).unwrap();
        assert_eq!(
            scene.channels()[4].route(),
            ChannelRoute::Bed {
                role_id: 6,
                xyz: [0.0, 1.0, 0.0]
            }
        );
        order[5] = BackLeft;
        assert!(ChannelScene::new(ChannelLayout::FiveOneFour, &order).is_err());
        assert!(ChannelScene::new(ChannelLayout::SevenOneTwo, &order).is_err());
    }
}
