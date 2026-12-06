# macOS now-playing from a host helper (bead pico-link-24wp.6)

Date: 2026-12-06. Tested on macOS 15.2 (this Mac), Spotify paused on a track. 15.4+ is from public reports only, not tested here.

## Answer
Yes on 15.2, via direct MediaRemote or AppleScript. From 15.4 direct MediaRemote is blocked for third-party binaries; it still works through an Apple-signed host binary (/usr/bin/perl) or per-app AppleScript.

## Options
1. **MediaRemote via dlopen (private).** TESTED on 15.2 (`spike/macos-now-playing/mediaremote_probe.m`, a C/ObjC equivalent of what Rust would do; from Rust the callback block needs the `block2` crate). `MRMediaRemoteGetNowPlayingInfo` returned 16 keys: title, artist, album, duration (143), elapsed (84.562) plus its timestamp, track/disc numbers, artwork identifier, MIME (image/jpeg), 768x768. No permission prompt. Works for any player (system-wide session). Playback state is a separate call (`MRMediaRemoteGetNowPlayingApplicationIsPlaying`); not exercised. Artwork bytes (`kMRMediaRemoteNowPlayingInfoArtworkData`) were NOT in the dict in this run (paused); the adapter README says artwork may arrive late. UNVERIFIED while playing: Andreas can run `clang -fobjc-arc -framework Foundation spike/macos-now-playing/mediaremote_probe.m -o /tmp/p && /tmp/p` while playing. Notifications exist (`kMRMediaRemoteNowPlayingInfoDidChangeNotification`, needs `MRMediaRemoteRegisterForNowPlayingNotifications`); polling elapsed+timestamp extrapolation is enough anyway.
   - **15.4+: blocked.** Keyboard Maestro forum and BetterTouchTool release notes: "macOS 15.4 doesn't allow third party apps to access the system's Now Playing information anymore". nowplaying-cli issue #28 open with no fix. Symbols still resolve; calls return nothing.
2. **mediaremote-adapter workaround (ungive, BSD-3).** Loads a helper framework through `/usr/bin/perl`, which carries an Apple entitlement for MediaRemote. `get`/`stream` print JSON (title, artist, album, playing, elapsedTime, duration, bundleIdentifier, artworkData base64 + MIME, which may arrive late). Reported working on 15.4+ and later. Needs the perl script and dylib bundled next to the helper. Maintainer states Apple can break it any time and provides a `test` command so apps can fall back. Rust crates wrap it: `media-remote` (0.3.x, recommends this route on 15.4+), `mediaremote-rs` (0.1.4, Jan 2026). Not vetted by us; crate maturity unknown.
3. **AppleScript / osascript, per app.** TESTED on 15.2: Spotify returned state, title, artist, duration (ms), position, artwork URL (https://i.scdn.co/..., 640px, fetch over HTTP for bytes). Gotchas: position printed with a locale decimal comma; needs an Automation (TCC) prompt per controlled app, first run; Spotify must be running (do not launch it by asking). Music.app exposes artwork as raw data (`data of artwork 1`) but not tested (not running). Pull only, no notifications; poll ~1 Hz. Works on 15.4+ and is documented, public scripting. Covers only the apps we write code for. A JXA gist reports a generic route working on 15.4+ and macOS 26 beta (not verified by us).
4. **MPNowPlayingInfoCenter.** Publisher API (an app sets its own info); cannot read other apps' sessions. Ruled out.
5. **Spotify Web API (`/me/player/currently-playing`).** Not run (needs app registration and OAuth). Spotify only, needs network and a user login/token store in the helper, rate limited (poll 1-3 s), gives artwork URL, progress, is_playing. Cross-platform, immune to macOS changes. Plan C.
6. **Other tools.** nowplaying-cli (broken on 15.4+, #28). media-control (Swift, uses option 2 under the hood, per reports; not verified).

## Recommendation for G2b
Layered macOS adapter behind one trait: (a) at start run the adapter's `test`; if it passes use the perl-adapter route (any player, artwork, streaming); (b) else AppleScript for Spotify then Music (poll 1 Hz, fetch artwork URL once per track); (c) Spotify Web API only if Andreas wants no-permission Spotify. Start with direct dlopen on <15.4 is not worth a code path: the perl route also works on 15.2 (not tested here; confirm in G2b). Bundle the adapter or vendor its 2 files (BSD-3, keep notice).

## Cannot do
- Anything while Apple closes the perl entitlement hole (the long-term risk, high: they already closed the direct path in one point release).
- Artwork via AppleScript for Spotify without a network fetch; browser tabs and non-Spotify/Music players under (b).
- Notifications under (b); polling only.

## 15.4+ risk
Direct private MediaRemote: dead. Perl workaround: works per reports, no Apple guarantee; revisit every macOS point release. AppleScript: low risk for Spotify/Music. The device must stay complete without the helper (per the ADR), so degradation to "no track block" is acceptable.

Sources: https://github.com/ungive/mediaremote-adapter ; https://github.com/kirtan-shah/nowplaying-cli/issues/28 ; https://forum.keyboardmaestro.com/t/beware-upgrading-to-macos-15-4-if-you-need-now-playing-data/40285 ; https://docs.rs/crate/media-remote/0.3.7/source/README.md ; https://gist.github.com/SKaplanOfficial/f9f5bdd6455436203d0d318c078358de
