# Now-playing comes from an optional cross-platform host helper

Date: 2026-12-06 · Status: Accepted

## Context
Andreas wants Spotify/now-playing info on the dongle screen. The device is a USB
sound card, so the host sends only audio. Headphones know nothing about what the
host plays, so AVRCP metadata cannot supply it. No bead existed for this.

## Decision
Now-playing comes from an **optional host helper written in Rust**, cross-platform,
pushing title/artist/state/position to the device over the iface-6 channel. The
device must be complete without it. Adapters are built one at a time after the
protocol is defined; macOS gets a feasibility spike first.

## Rationale
- The host is the only party that knows what is playing.
- Rust matches the existing core; the per-OS adapters, not the language, are the
  porting cost. The wire protocol is the shared part.

## Alternatives
- Web companion feature (Chromium tab open, Spotify Web API over WebUSB): fits the
  2026-09-26 ADR but needs a tab open; not chosen.
- AVRCP controller toward the headphones: no source for the data.
- Drop the feature: media keys already cover control.

## Consequences
- Amends "no app on the host" to "never required".
- Risk: macOS now-playing (MediaRemote) is private and may be restricted for
  third-party apps (unverified recollection, macOS 15.4+). Fallbacks: AppleScript
  for Spotify, Spotify's own API.
- Windows (media session API) and Linux (MPRIS) are documented and have Rust bindings.
