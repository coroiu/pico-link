# Helper distribution: how end users install and run the now-playing helper

Date: 2026-12-06 · Bead: pico-link-wrlb · Author: Ada · Status: Proposed (nothing published)
Inputs: ADR `2026-12-06-optional-host-helper-for-now-playing.md`, design
`2026-12-06-now-playing-protocol.md`, finding `2026-12-06-macos-now-playing.md`, `helper/` at `2119c2a`.

## Recommendation (read this, skip the rest if you trust it)

1. **Ship prebuilt from CI as a GitHub Release asset under a separate tag prefix `helper-v*`** (the firmware
   workflow triggers on `v*`, which does not match). One universal macOS tarball: helper + the
   mediaremote-adapter prebuilt at the pinned commit + licence files + an install script. No compiler on user machines.
2. **Stage 0 (friends, now, $0):** `curl` + `tar` + `install.sh`, unsigned, a per-user LaunchAgent. Files fetched by `curl`
   carry no quarantine attribute, so Gatekeeper never sees them.
3. **Stage 1 ($0, Andreas creates one repo):** a Homebrew **formula** (not a cask) in a personal tap, installing the same
   prebuilt tarball, with a `service do` block so `brew services start pico-link-helper` is the autostart and
   `brew upgrade` is the update path.
4. **Stage 2 ($99/yr, only if strangers who will not use a terminal matter):** Developer ID signing + notarization in CI,
   then a signed `.pkg`. It also makes the AppleScript Automation grant survive updates.
5. **Fix two things before any public release:** (a) the device uses **PID 0x000C, which Raspberry Pi assigned to its
   Debug Probe**, and the helper opens the *first* 2E8A:000C device; (b) the helper statically links **libusb
   (LGPL-2.1)** via rusb. Swap rusb for `nusb` (pure Rust, MIT/Apache) and match the device by its iface-7 class triple.
6. **USB access:** macOS needs nothing; Windows needs nothing (MS OS 2.0 already binds WinUSB to iface 7); Linux needs one
   udev rule with `TAG+="uaccess"`, installed as root once (rules out AppImage as the main Linux format).
7. **No self-updater.** Package managers update; the helper only reports its version and protocol on `status`.
8. **Decisions for Andreas** are listed in section 8.

---

## 1. What exists today (measured, `2119c2a`)

- `helper/` is a standalone Cargo workspace (not in the root workspace), Rust 1.89, one binary
  `pico-link-helper` with subcommands `demo` and `macos [--dry-run]` (`helper/src/main.rs:24-40`).
- macOS source layers: perl mediaremote-adapter first, AppleScript fallback (`helper/macos/README.md`). The adapter is
  **not vendored**: `helper/macos/fetch-mediaremote-adapter.sh` clones ungive/mediaremote-adapter at pin
  `9e9dcbe4f05e322a35e818c256b3e960c3a74f28`, builds it with cmake + clang, copies the framework, test client, perl script
  and its `LICENSE` to `~/Library/Application Support/pico-link-helper/mediaremote-adapter`. The script does not sign
  explicitly; the arm64 linker ad-hoc signs automatically. Lookup: `PICO_LINK_MRA_DIR` env, else that App Support path
  (`helper/src/macos/mod.rs:33,112`). It never looks next to the binary.
- AppleScript never launches Spotify/Music (`is running` guard, `helper/src/macos/osa.rs:25`). Good for first run.
- Transport: rusb 0.9, `open_device_with_vid_pid(0x2E8A, 0x000C)` then claim iface 7 (`helper/src/transport.rs:14-53`).
  `try_open()` discards the error (`transport.rs:84`), and libusb's open-by-VID/PID returns NULL on *any* failure, so
  "permission denied" (Linux), "not plugged in" and "old firmware without iface 7" are indistinguishable: silent
  10 s retry forever.
- Protocol mismatch: `Status::decode` rejects `np_proto != 1` (`helper/src/proto.rs:166`); `sync.rs:97` turns it into a
  generic `Io` error, i.e. reconnect churn with no user-facing explanation.
- Single-instance lock in `std::env::temp_dir()` (`helper/src/lock.rs:26`): per-user on macOS (`$TMPDIR`), but `/tmp` on
  Linux, where user B would fail to open user A's lock file and exit.
- `helper/Cargo.toml` has **no `license` field** and no `publish = false`.
- Repo `coroiu/pico-link` is PUBLIC; firmware releases already exist (`v0.1.0`, 2026-10-19) via `firmware.yml` on `v*`
  tags. The web companion deploys to GitHub Pages from pushed `main` (`web-pages.yml`, paths `web/**`).
- Device side: iface 7 is vendor class 0xFF / subclass 0x02 / protocol 0x01 (`firmware/src/usb_descriptors.h:196`), with
  its own MS OS 2.0 function subset (WINUSB compatible ID + its own DeviceInterfaceGUID, `usb_descriptors.c:271-279`),
  bcdDevice 0x0104.

## 2. macOS

### 2.1 Install path, compared

| Path | User needs | Gatekeeper | Updates | Verdict |
|---|---|---|---|---|
| `cargo install --git` | Rust, Xcode CLT, cmake (adapter) | n/a | manual | developers only (today's state) |
| curl + tar + install.sh from a Release | Terminal, one line | not involved: curl sets no quarantine xattr | re-run script | **Stage 0** |
| Homebrew formula, personal tap, prebuilt bottle-less tarball | Homebrew | not involved for formulae (unverified for current brew; quarantine is applied to casks) | `brew upgrade` | **Stage 1** |
| Homebrew cask | Homebrew | casks are quarantined; unsigned casks need a manual override, and Homebrew 5.0 deprecated `--no-quarantine` | `brew upgrade` | wrong shape: a cask is for `.app`/`.pkg`; only after Stage 2 |
| Notarized `.pkg` / `.dmg` from a browser | nothing | passes cleanly only when Developer ID signed and notarized | Sparkle or manual | **Stage 2** |
| Unsigned `.pkg`/`.dmg` from a browser | System Settings > Privacy & Security > Open Anyway (macOS 15 removed the Control-click bypass; from memory, not re-fetched) | blocked by default | manual | never: worst of both |

Sources: Homebrew 5.0.0 notes, "Casks without codesigning are deprecated. We will disable all Homebrew/homebrew-cask casks
that fail Gatekeeper checks in September 2026" and "--no-quarantine and --quarantine flags have been deprecated"
(https://brew.sh/2025/11/12/homebrew-5.0.0/). The September 2026 disable applies to the official cask tap, not personal
taps, but the flag removal applies everywhere. Formula `service do` blocks: https://docs.brew.sh/Formula-Cookbook
(section "Service files"). A formula in a personal tap may install a prebuilt binary; homebrew-core would not accept a
non-OSI licence, which is irrelevant to a personal tap.

### 2.2 Is Developer ID signing / notarization needed?

- **Not for Stages 0-1.** Gatekeeper assesses files carrying `com.apple.quarantine`, which the downloading app sets
  (browsers, Mail, AirDrop). `curl` and Homebrew formula downloads do not set it. Arm64 code must be signed to run at
  all, but the linker's automatic ad-hoc signature satisfies that (this is how the helper and the locally built adapter
  run today).
- **The perl adapter specifically:** `/usr/bin/perl` is the Apple-signed host that loads `MediaRemoteAdapter.framework`
  (the point of the workaround). It already loads an ad-hoc-signed framework on this Mac, so library validation is not
  enforced against it today. Risk: if a **quarantined** framework is loaded (browser-downloaded archive), Gatekeeper
  assesses it on load and an unsigned one is blocked (unverified for dlopen-from-perl; reasoning from Gatekeeper's
  library assessment since 10.15). Another reason to avoid browser downloads before Stage 2.
- **TCC / Automation for the AppleScript fallback:** TCC keys the grant to the *responsible* process's code identity.
  From a terminal the prompt names Terminal/iTerm. Under a LaunchAgent the helper is responsible itself; for an ad-hoc
  binary its identity is the cdhash, which changes with every build, so **each update re-prompts** (unverified on this
  Mac; consistent with TCC's designated-requirement model). Developer ID gives a stable designated requirement, so the
  grant survives updates. The MediaRemote layer needs no TCC prompt (finding, tested 15.2), so most users never hit this.
- **Notarization requirements if we do Stage 2:** hardened runtime on the helper executable; every Mach-O in the archive
  signed with the Developer ID (helper, the framework, the test client); `notarytool submit --wait` then staple (staple
  works on `.pkg`/`.dmg`/`.app`, not on a bare binary in a tarball, so Stage 2 means a `.pkg`). The helper spawns
  `/usr/bin/perl` and `osascript` as child processes; hardened runtime does not restrict spawning. No entitlement is
  needed for IOKit USB access to a vendor interface.
- **Cost:** Apple Developer Program 99 USD per membership year (verified,
  https://developer.apple.com/programs/whats-included/ and https://developer.apple.com/support/enrollment/).

### 2.3 Universal binary in CI

GitHub `macos-14`/`macos-15` runners are arm64. Build `aarch64-apple-darwin` and `x86_64-apple-darwin` (rustup target
add), `lipo -create`. Adapter: `cmake -DCMAKE_OSX_ARCHITECTURES="arm64;x86_64"`. `/usr/bin/perl` is universal and loads
the slice matching its own arch, so a universal framework is required, not optional, for Intel users. Intel is cheap to
keep while it is one flag; drop it when Homebrew drops Intel macOS (5.0 notes announce the timescale).

### 2.4 Shipping the adapter prebuilt

Move `fetch-mediaremote-adapter.sh`'s build into the release job (same pin, same `rev-parse` check), package the four
files plus its `LICENSE` and `PINNED_COMMIT` under `libexec/mediaremote-adapter/` in the tarball. The helper must look
**next to its own binary** (`current_exe()/../libexec/mediaremote-adapter`) before the App Support path, so a package
manager install is self-contained and the user-dir install keeps working for developers. Keep the fetch script for
developers. Bumping the pin stays a reviewed change (README rule); a macOS update that breaks the adapter now needs a
helper release, and until then the self-test fails and AppleScript takes over (already designed).

### 2.5 Login autostart

| Option | Needs | Verdict |
|---|---|---|
| `~/Library/LaunchAgents/<label>.plist`, RunAtLoad + KeepAlive | a plist; `launchctl bootstrap gui/$UID` | **Stage 0** (written by `install.sh` / `pico-link-helper autostart on`) |
| `brew services` | the formula's `service do` block, which generates exactly that plist | **Stage 1** |
| `SMAppService.agent(plistName:)` | an app bundle with the plist in `Contents/Library/LaunchAgents` | only with a Stage 2 `.app`; nothing to gain before |
| Menu-bar app | an app bundle, UI code, a GUI framework | not now: the device screen is the UI; revisit if users ask "is it running?" and `status` is not enough |

macOS 13+ shows a "Background item added" notice and lists the agent under System Settings > General > Login Items
(by binary name when unsigned, by developer name when signed). That is acceptable and doubles as discoverability.
KeepAlive must be paired with the helper exiting non-zero only on real faults; the single-instance lock exit (another
copy running) should exit 0 to avoid a launchd respawn loop, or the plist uses `KeepAlive = { SuccessfulExit = false }`.

## 3. USB access per OS

- **macOS:** nothing. No kernel driver binds a vendor-class interface; libusb (or nusb) claims iface 7 as the user. Two
  claimants on one interface collide (EBUSY), which is why `status` must not open USB (section 5).
- **Windows:** nothing to install. The firmware's MS OS 2.0 descriptor set already gives iface 7 its own WINUSB
  compatible ID and DeviceInterfaceGUID (`usb_descriptors.c:271-279`); bcdDevice was bumped to 0x0104 so PCs that cached
  the older descriptor re-read it. libusb's and nusb's Windows backends open WinUSB-bound interfaces of a composite
  device per interface. Verify on a real Windows PC as part of bead .8 (protocol doc already lists this check).
- **Linux:** one rule, `/etc/udev/rules.d/70-pico-link.rules`:
  `SUBSYSTEM=="usb", ATTRS{idVendor}=="2e8a", ATTRS{idProduct}=="000c", TAG+="uaccess"`. The number must sort before
  `73-seat-late.rules`, which turns the `uaccess` tag into an ACL for the active seat user. Needs root once, so it belongs
  in a `.deb`/`.rpm` or an install script that runs `sudo`. AppImage and Flatpak cannot install it (Flatpak also sandboxes
  USB). With the PID collision below, this rule also grants the seat user access to any Raspberry Pi Debug Probe
  (harmless, but another reason for an own PID).

### 3.1 The PID collision (found during this design)

`USBD_PID 0x000C` (`firmware/src/usb_descriptors.c:58`) is assigned by Raspberry Pi to the **Raspberry Pi Debug Probe**
(https://github.com/raspberrypi/usb-pid, Readme table row 0x000C). Consequences: the helper opens the first matching
device, so with a Debug Probe plugged in first it may never find Pico Link; OpenOCD/probe-rs/udev rules for the Debug
Probe will treat Pico Link as one. Raspberry Pi sub-licenses PIDs under 0x2E8A free via an application form (same page).
Two-part fix: (a) now, in the helper: enumerate all 2E8A:000C devices and pick the one with an interface of class 0xFF /
subclass 0x02 / protocol 0x01; (b) before public distribution, Andreas applies for an own PID; changing it needs the
coordinated change listed in the media-keys design section 2.5 (the reason it was not bumped) plus the web companion's
WebUSB filter and `tools/usb-console`.

## 4. Windows and Linux packaging (implications only; adapters are bead pico-link-24wp.8)

- **Prerequisite in the helper:** a platform-default `run` subcommand. Service files must not name `macos`; they say
  `pico-link-helper run` and the binary picks its source by OS.
- **Windows:** a single portable `.exe` (no installer needed: no driver, no admin). Scoop bucket manifest first (a JSON
  file in a repo; no signing required, no admin); winget later (manifest PR to microsoft/winget-pkgs, which scans
  installers; unsigned is accepted but SmartScreen warns on browser downloads; unverified). Autostart: HKCU
  `Software\Microsoft\Windows\CurrentVersion\Run` value written by `pico-link-helper autostart on` (no admin, no Task
  Scheduler). MSI/MSIX only if signing is bought; MSIX requires a signature anyway. Windows code signing options (Azure
  Trusted/Artifact Signing, about 10 USD/month; individual eligibility restricted by region) are unverified and not
  needed before strangers download it in a browser. Build: rusb on Windows needs vcpkg or vendored libusb; nusb needs
  neither.
- **Linux:** tarball + `install.sh` (udev rule via sudo, binary to `~/.local/bin`, systemd **user** unit
  `~/.config/systemd/user/pico-link-helper.service`, `systemctl --user enable --now`). The user unit runs inside the
  graphical session, so the MPRIS D-Bus session bus is reachable. Later `.deb`/`.rpm` via `cargo-deb` /
  `cargo-generate-rpm` carrying the udev rule in `/usr/lib/udev/rules.d` and the unit in `/usr/lib/systemd/user`. Move
  the lock to `$XDG_RUNTIME_DIR`. Not AppImage (cannot install udev rules).

## 5. Update, uninstall, versioning, compatibility, diagnostics, first run

- **Updates:** package managers (`brew upgrade`, `scoop update`, `apt`), or re-running `install.sh`. No self-updater:
  replacing your own binary safely needs a signed update channel, and an unsigned self-updater is a remote code
  execution path. Optional later: `status` notes "newer release available" from the GitHub Releases API, off by default.
- **Uninstall:** `install.sh --uninstall` (bootout + delete plist, binary, libexec, App Support dir, logs);
  `brew services stop && brew uninstall`; Linux removes unit + udev rule (sudo). Document that the TCC Automation grant
  stays in System Settings until removed there (`tccutil reset AppleEvents <id>` only works with a bundle id).
- **Versioning:** helper semver from `helper/Cargo.toml`, tags `helper-vX.Y.Z`, independent of firmware `vX.Y.Z`.
  `--version` prints the helper version, `np_proto` it speaks, and the adapter pin.
- **Helper/firmware compatibility:** the contract is `np_proto` (byte 0 of NP_GET_STATUS; device rejects unknown
  messages; appended status fields are ignored by design, `proto.rs` tests). Rule: bump `np_proto` only for breaking
  changes; additive changes ride capability bits. On mismatch the helper enters a distinct **Incompatible** state: log
  once ("firmware speaks np_proto N, helper speaks 1: update the helper / the firmware"), stop retrying at 10 s
  (back off to 60 s), and show it in `status`. Old firmware without iface 7 is a separate "device found, no now-playing
  interface: update firmware" message, which the enumeration fix makes distinguishable from "not plugged in".
- **Diagnostics:** the daemon writes `status.json` (state, device serial, np_proto, source layer and why, last error,
  last track title, timestamp) to its data dir on every state change. `pico-link-helper status` reads that file plus the
  lock-holder pid; it never opens USB (it would collide with the daemon's claim on macOS/Windows). Logs: macOS
  `~/Library/Logs/pico-link-helper.log` (LaunchAgent `StandardErrorPath`; brew services uses its own `log_path`),
  Linux journald (`journalctl --user -u pico-link-helper`), Windows `%LOCALAPPDATA%\pico-link-helper\helper.log`.
  Logging must be state-change-only: a 10 s retry loop must not grow a log forever.
- **First run:** device unplugged: "waiting for Pico Link" once, idle retry (exists). Linux permission denied: say "found
  the device but cannot open it: install the udev rule" (needs the error kept, section 1). Spotify not running: nothing
  playing, device shows no track block (device must be complete without the helper, ADR). Adapter self-test fails: log
  the reason, use AppleScript, `status` shows "source: AppleScript (MediaRemote adapter unavailable: <reason>)". First
  AppleScript use triggers the Automation prompt; `install.sh` should say this will happen once.

## 6. Licensing and publishing hazards

- **PolyForm Noncommercial 1.0.0 binaries:** redistribution is licensed (Distribution License) provided every recipient
  gets the terms or their URL plus every `Required Notice:` line (`LICENSE.md` Notices section; the line is in `NOTICE`).
  So each archive and package ships `LICENSE.md` and `NOTICE`. `helper/Cargo.toml` should declare
  `license = "PolyForm-Noncommercial-1.0.0"` (an SPDX id) and `publish = false`. Homebrew formulae carry a `license`
  field; a personal tap accepts it. Commercial users are not licensed; the README already says so.
- **mediaremote-adapter (BSD-3-Clause):** redistributing binaries requires reproducing its copyright notice, conditions
  and disclaimer "in the documentation and/or other materials". Ship its `LICENSE` in `libexec/mediaremote-adapter/`
  (the fetch script already copies it) and include it in `THIRD_PARTY_LICENSES`. Do not use the author's name to promote.
- **libusb (LGPL-2.1), the real hazard.** rusb's `libusb1-sys 0.7.0` builds and statically links bundled libusb 1.0.27
  on macOS when `pkg-config` does not find a system libusb (its `build.rs:221`). The debug binary on this Mac links no
  libusb dylib (`otool -L`), so it is the static copy. Shipping a statically linked LGPL library obliges us to let users
  relink against a modified libusb (LGPL-2.1 section 6) and to permit modification "for the customer's own use", which
  sits awkwardly next to PolyForm NC's restrictions (unverified legal reading; not a lawyer). Sustainable fix: replace
  rusb with **nusb** 0.2.x (pure Rust, `Apache-2.0 OR MIT`, Windows/macOS/Linux, crates.io API checked 2026-12-06).
  It also removes the C toolchain and vcpkg from Windows builds. Cost: rewrite `helper/src/transport.rs` (control
  transfers + claim), roughly a day. The quick path (dynamic libusb from Homebrew as a formula dependency) works only
  for the brew route and leaves tarball and Windows users with the problem.
- **Dependency inventory** (`cargo metadata`, normal + build deps of `pico-link-helper`, 2026-12-06): 25 MIT OR
  Apache-2.0; 9 MIT (block2, cfg_aliases, libusb1-sys, nix, objc2, objc2-encode, rusb, simd-adler32, zmij); BSD-3-Clause
  OR Apache-2.0 (moxcms, pxfm: elect Apache); MIT/Apache/Zlib multi (zune-core, zune-jpeg, miniz_oxide, bytemuck,
  dispatch2, adler2); Unlicense OR MIT (memchr, byteorder-lite); BSD-3-Clause (deunicode); Zlib (zlib-rs);
  (MIT OR Apache-2.0) AND Unicode-3.0 (unicode-ident, build-time only). Plus the vendored C libusb (LGPL-2.1) inside
  libusb1-sys. No GPL. All permissive ones require notice reproduction: generate `THIRD_PARTY_LICENSES` with
  `cargo-about` in the release job and fail the job on a licence outside an allow-list.
- **LDAC NOTICE** is irrelevant to the helper (firmware only).
- **USB PID** (section 3.1): distributing a product on another product's PID is the publishing hazard most likely to
  cause real user-facing bugs.

## 7. Staged plan

| Stage | Who it serves | Deliverable | Cost | Gate to start |
|---|---|---|---|---|
| **0** | friends with a Mac and Terminal | `helper-v0.1.0` GitHub Release: universal tarball (helper, prebuilt adapter, LICENSE.md, NOTICE, THIRD_PARTY_LICENSES, install.sh with LaunchAgent and `--uninstall`); one documented line `curl -L <asset> \| tar xz && ./pico-link-helper/install.sh` | $0; about 3 beads of Ruby work (CLI, nusb transport, release job + installer) | Andreas approves publishing a Release on the public repo. nusb swap and device matching done first. |
| **1** | Mac users with Homebrew | personal tap formula installing the Release tarball, `service do` block, `brew install coroiu/pico-link/pico-link-helper`; Linux tarball + udev + systemd user unit once the Linux adapter exists; Scoop manifest once the Windows adapter exists | $0; a tap repo; about 1 bead per OS | Andreas creates `coroiu/homebrew-pico-link` (or accepts `brew tap coroiu/pico-link https://github.com/coroiu/pico-link` with a `Formula/` dir in this repo, which costs an extra command). Own USB PID applied for. |
| **2** | non-terminal users | Developer ID signed + notarized `.pkg` (and then a cask), stable TCC grant; optionally winget, `.deb`/`.rpm` | 99 USD/yr; signing secrets in GitHub Actions; about 1-2 beads | Evidence of demand from non-developers, and Andreas buys the membership. |

Explicitly not planned: a menu-bar app, a self-updater, AppImage, MSIX, crates.io publication.

## 8. Decisions for Andreas

1. Publish helper Releases on the public `coroiu/pico-link` under `helper-v*` tags? (Recommend yes, at Stage 0.)
2. Tap location: new repo `coroiu/homebrew-pico-link` (one-command install) vs `Formula/` in this repo (two commands, no new
   repo). Recommend the new repo.
3. Apply to Raspberry Pi for an own USB PID before public distribution? (Recommend yes; free; outward-facing form.)
4. Buy the Apple Developer ID (99 USD/yr)? Recommend **not yet**: defer to Stage 2 on evidence of non-terminal users.
5. Accept the nusb swap (about a day) rather than shipping LGPL libusb statically? Recommend yes.

## 9. Implementation beads

Created from this design, each related to pico-link-wrlb (IDs filled in below).

| Bead | What | Depends on | Gate |
|---|---|---|---|
| pico-link-jucr | nusb transport, match by iface-7 class triple, distinct open errors | none | none |
| pico-link-91gc | CLI: run, status, --version, autostart, Incompatible state, adapter lookup next to binary, licence fields, lock path | jucr | none |
| pico-link-izax | Release workflow: universal tarball + prebuilt adapter + licences, draft Release on helper-v tags | 91gc, jucr | publishing the draft: Andreas |
| pico-link-ab0b | Stage 0 install.sh with LaunchAgent and --uninstall | izax | none |
| pico-link-f804 | Stage 1 Homebrew tap formula with brew services | ab0b | Andreas creates the tap repo |
| pico-link-mab8 | Own USB PID (0x000C is the RPi Debug Probe), coordinated change | none | Andreas applies to Raspberry Pi |
| pico-link-ew0g | Stage 2 Developer ID signing, notarization, signed pkg | f804 | Andreas buys the membership |
| pico-link-957c | Linux and Windows packaging | pico-link-24wp.8, izax | none beyond the adapters |
