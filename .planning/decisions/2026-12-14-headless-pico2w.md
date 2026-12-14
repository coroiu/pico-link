# Headless Pico 2 W is a supported board

Date: 2026-12-14. Status: accepted (Andreas). Epic pico-link-g40i (GitHub issue 5).

## Context
A stock Raspberry Pi Pico 2 W has the same CYW43 radio and SRAM as the reference
board, but no screen, no buttons, no PSRAM and 4 MB of flash. Study:
`.planning/design/2026-12-14-screenless-pico2w.md`.

## Decision
`-DPICO_BOARD=pico2_w` is a supported board, screenless only. The web companion is
its only user interface.

## Rationale
It is the cheapest and most available hardware that can run Pico Link, and most of
the control path (core radio ops, web EQ/codec/backup) already exists.

## Alternatives
- Mirror the panel over USB: about 3 fps and a d-pad emulator as the product UX.
  Rejected (ADR 2026-09-26, amendment 2).
- A Pico 2 W with the Waveshare LCD: not a supported profile.

## Consequences
- On boards without a display the web is required. This is the one exception to
  "the web companion is optional" (ADR 2026-09-26); screen boards are unchanged.
- No control may exist only on the panel for long: whatever a headless user needs
  must get a host op.
- Flash store offsets derive from `PICO_FLASH_SIZE_BYTES`; 16 MB boards keep the
  same addresses.
- Album art, cover transition and other panel features do not exist there.
- The onboard LED is the only local status.
