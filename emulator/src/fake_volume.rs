//! A stand-in for the firmware's canonical volume (`firmware/src/volume.c`):
//! applies the knob's step and reports the new level back.

use pico_link_core::app::{Event, VolumeSource, VolumeState};
use pico_link_core::App;

pub struct FakeVolume {
    state: VolumeState,
}

impl FakeVolume {
    /// Starts at `percent`, as if the computer had set it.
    pub fn seed(app: &mut App, percent: u8) -> Self {
        let silent = VolumeState { level: 0, muted: false, source: VolumeSource::Host };
        let level = silent.stepped_level(i16::from(percent));
        app.handle_event(Event::VolumeChanged { level, muted: false, source: VolumeSource::Host });
        Self { state: VolumeState { level, ..silent } }
    }

    /// Call once per frame.
    pub fn step(&mut self, app: &mut App) {
        let Some(delta) = app.take_volume_step() else { return };
        let level = self.state.stepped_level(delta);
        if level != self.state.level {
            self.state = VolumeState { level, muted: false, source: VolumeSource::Device };
            app.handle_event(Event::VolumeChanged { level, muted: false, source: VolumeSource::Device });
        }
    }
}
