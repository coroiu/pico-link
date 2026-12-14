import type { EnvScreen } from "./envState";

const DONGLE = (
  <div className="field-dongle relative mb-6 ml-4.5 flex h-14 w-30 items-center justify-center">
    <div className="field-dongle-screen h-9 w-9" />
  </div>
);

interface ConnectScreensProps {
  screen: Exclude<EnvScreen, { kind: "home" }>;
  onConnect: () => void;
  /** Opens the firmware installer; offered on every one of these screens. */
  onInstall: () => void;
}

/**
 * The non-Home environment states (mock's `STATES`): browser unsupported,
 * first-time/return connect, chooser-cancelled, device busy elsewhere, and
 * firmware too old. Design of record: UMA DESIGN on pico-link-jyhk.8's
 * environment-states section; text verbatim from the mock.
 */
export function ConnectScreens({ screen, onConnect, onInstall }: ConnectScreensProps) {
  const install = (
    <p className="field-install mt-6 pt-4">
      New, blank or outdated board?{" "}
      <button type="button" onClick={onInstall} className="field-btn field-btn--tertiary field-install-link" data-testid="install-firmware">
        Install or update firmware
      </button>
    </p>
  );

  if (screen.kind === "nochromium") {
    return (
      <div className="field field-connect mx-auto mt-[8vh] max-w-[560px]" data-testid="state-nochromium">
        {DONGLE}
        <h1 className="field-title mb-3">This page needs Chrome or Edge</h1>
        <p className="field-connect-body mb-3.5">
          The companion talks to Pico Link over WebUSB, which only Chromium browsers on a computer support: Chrome, Edge, Opera, Brave.
        </p>
        <p className="field-connect-body field-connect-body--strong mb-3.5">
          A Pico Link with a screen does not need this page: pairing, switching headphones, codec and effects all work on it. One without a screen is set up from this page, in one of those browsers.
        </p>
        {install}
      </div>
    );
  }

  if (screen.kind === "busy") {
    return (
      <div className="field field-connect mx-auto mt-[8vh] max-w-[560px]" data-testid="state-busy">
        {DONGLE}
        <h1 className="field-title mb-3">Pico Link is open somewhere else</h1>
        <p className="field-connect-body mb-3.5">Another tab or app is already talking to it. Close the companion there, then retry. One page at a time.</p>
        <div className="mt-5.5 flex gap-2.5">
          <button type="button" onClick={onConnect} className="field-btn field-btn--primary" data-testid="connect-retry">
            Retry
          </button>
        </div>
        {install}
      </div>
    );
  }

  if (screen.kind === "oldfw") {
    return (
      <div className="field field-connect mx-auto mt-[8vh] max-w-[560px]" data-testid="state-oldfw">
        {DONGLE}
        <h1 className="field-title mb-3">Firmware update needed</h1>
        <p className="field-connect-body mb-3.5">
          This Pico Link speaks an older protocol than this page. Everything on the device still works; only the companion needs newer firmware.
        </p>
        {install}
      </div>
    );
  }

  // "connect": first visit or chooser-cancelled, distinguished only by `note`.
  return (
    <div className="field field-connect mx-auto mt-[8vh] max-w-[560px]" data-testid="state-connect">
      {DONGLE}
      <h1 className="field-title mb-3">Connect your Pico Link</h1>
      <p className="field-connect-body mb-3.5">
        Plug it in, then pick <b>Pico Link</b> in the list your browser shows. Once per computer; after that this page connects by itself.
      </p>
      {screen.note ? (
        <div className="field-note mt-3.5" data-testid="connect-note">
          {screen.note}
        </div>
      ) : null}
      <div className="mt-5.5 flex gap-2.5">
        <button type="button" onClick={onConnect} className="field-btn field-btn--primary" data-testid="connect-button">
          Connect
        </button>
      </div>
      <p className="field-hint mt-5.5">Audio keeps playing while this page is open. It manages your headphones and effects, nothing else.</p>
      {install}
    </div>
  );
}
