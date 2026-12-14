# Pico Link web companion

Vite + React + TypeScript. Not a Cargo workspace member and not built by the
firmware toolchain -- its only coupling to `core/` is committed fixture files
(`fixtures/telemetry/`, landing on `pico-link-jyhk.9`) plus hand-ported
constants that a test asserts against. See the FERN DESIGN comment on
`pico-link-jyhk.8` for the full design.

## Develop

```bash
npm install
npm run dev      # http://localhost:5173, runs against FakeTransport (see below)
npm test         # vitest
npm run build    # tsc -b && vite build -> dist/
npm run lint     # oxlint
```

`vite.config.ts` sets `base: "./"` so the built `dist/` works from any static
host path (a GitHub Pages project subpath, a plain file server, etc).

## Fonts

The update wizard (the `.field` scope in `src/index.css`) uses Geist and Geist
Mono, self-hosted from `src/assets/fonts/` -- the variable woff2 files from the
npm package `geist` 1.9.2, copied in rather than depended on. They are SIL Open
Font License 1.1 (Copyright (c) 2023 Vercel, in collaboration with
basement.studio): the licence text is `src/assets/fonts/OFL.txt`, shipped with
the site as `public/LICENSE.geist`, and credited in the repo's `NOTICE`. The
page loads nothing from a font host or any other third-party origin.

## No hardware needed

The `Transport` interface (`src/transport/types.ts`) is the seam that makes
the page hardware-optional:

- `FakeTransport` (`src/transport/fake.ts`) -- a scripted device model, the
  dev page's default. Injectable latency and stalls.
- `ReplayTransport` (`src/transport/replay.ts`) -- plays back a captured real
  session (`tools/usb-console`'s pyusb poller, `--record`) with no board
  attached.
- `WebUsbTransport` (`src/transport/webusb.ts`) -- real hardware over WebUSB.
  Stub only; the session layer (chooser, reconnect, single-flight queue,
  pacing) is `pico-link-jyhk.11`.

`?dev` opens `src/dev/DevPage.tsx` (raw telemetry readout over `FakeTransport`). The app itself runs without
hardware with `?fake=1` (`&headless=1` for a Pico 2 W with its button); see the knobs in `src/app/demo.ts`, `src/dev/` and `?tab=home|headphones|sound|dongle`.

## Layout

Design of record: `.planning/design/2026-12-14-web-redesign.md`.

- `src/app/` -- the shell and everything that is not one destination: `CompanionApp` (session lifecycle and
  routing), `Shell` (sidebar / bottom tabs, dongle card, status pill), `Gate`, `UnpluggedDialog`,
  `ControllerDownBanner`, `appContext` (`useApp()`, what every page gets), `wizard/` (update / install).
- `src/pages/<home|headphones|sound|dongle>/` -- one directory per destination: its page component, its
  stylesheet and everything only it uses. Pages take no props; they read `useApp()`.
- `src/components/` -- shared: `ui/` (`Card`, `Alert`, `Segmented`, `Switch`, `Stepper`, `Dialog`, `PageHead`,
  `useToast`, `button`), `BoardArt` (the only board illustration) and `boardLed`, `Icon`.

Styles: tokens and cross-page classes in `src/index.css`, shell and gate in `app/shell.css`, primitives in
`components/ui/ui.css`, everything else in the page's own stylesheet.

The web never configures anything that belongs to the screen (brightness, screensaver, on-screen alerts, views).

## Wire protocol

`src/proto/telemetry.ts` and `src/proto/info.ts` are hand-ported TS mirrors
of `core/src/app/telemetry.rs`'s `HomeSnapshot` wire format and the C
`pl_cfg_info_wire_t` GET_INFO struct respectively. Per the design's "core
emits, JS asserts" rule, nothing here is a second source of truth -- once
`pico-link-jyhk.9` lands `fixtures/telemetry/`, this module's tests move to
assert against those committed fixtures instead of only round-tripping
locally encoded test data.

## Theme

Dark Field only. Colours are CSS custom properties on `:root` in `src/index.css`
(`.planning/design/2026-12-09-field-web-tokens.md`). Canvases (the meter, the EQ curve) read them with
`getComputedStyle` at draw time and draw on `requestAnimationFrame`, never through React state at 30 Hz.
