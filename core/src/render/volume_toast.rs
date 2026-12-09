//! The volume toast as the renderer is told about it: a phase and a body.
//! The renderer owns geometry; `App` owns the clock (`app/volume_toast.rs`).
//! Types only for now: nothing draws or keys on a toast yet.

use crate::app::VolumeState;

use super::hero::{HeroVolume, HeroVolumeSource, Silenced};
use crate::app::VolumeSource;

/// Where the toast is in its life. Only `Rest` is produced until motion exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastPhase {
    Enter1,
    Enter2,
    Rest,
    Exit1,
}

/// What the pill says: the level, or the same words Home uses when silenced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastBody {
    Level { percent: u8 },
    Words(&'static str),
}

impl ToastBody {
    /// The drawn body of a reading. Muted outranks zero, as on Home. While
    /// muted the percent is not drawn, so it is not part of the body.
    #[must_use]
    pub fn of(volume: &VolumeState) -> Self {
        let hero = HeroVolume {
            percent: volume.percent(),
            muted: volume.muted,
            source: match volume.source {
                VolumeSource::Host => HeroVolumeSource::Host,
                VolumeSource::Sink | VolumeSource::Device => HeroVolumeSource::Other,
            },
        };
        match Silenced::of(hero) {
            Some(silenced) => Self::Words(silenced.label()),
            None => Self::Level { percent: hero.percent },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeToast {
    pub phase: ToastPhase,
    pub body: ToastBody,
}
