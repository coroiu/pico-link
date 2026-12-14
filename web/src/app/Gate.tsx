// The screens before there is a usable link: connect, chooser cancelled, unsupported browser, open elsewhere,
// firmware too old. The blank-board install entry is on every one of them.
import type * as React from "react";
import { Icon } from "../components/Icon";
import type { EnvScreen } from "./envState";
import "./shell.css";

interface GateProps {
  screen: Exclude<EnvScreen, { kind: "home" }>;
  onConnect: () => void;
  /** Opens the firmware installer / updater. */
  onInstall: () => void;
  /** The firmware version the board reported, if it got that far. */
  version?: string;
}

export function Gate({ screen, onConnect, onInstall, version }: GateProps) {
  let title: string;
  let body: React.ReactNode;
  let action: React.ReactNode = null;
  let extra: React.ReactNode = null;

  if (screen.kind === "nochromium") {
    title = "This browser can't talk to USB devices";
    body = (
      <>
        <p className="pl-lead">
          Pico Link is set up over <b>WebUSB</b>. Chrome, Edge and other Chromium browsers on a computer have it. Safari and Firefox do not.
        </p>
        <p className="pl-lead mt-3">Open this page in one of those. Your dongle keeps playing meanwhile, and it remembers everything you set here.</p>
      </>
    );
    extra = (
      <div className="field-card mt-6">
        <h2 className="field-card-title mb-1">Without this page</h2>
        <p className="field-text">
          <b>Pico 2 W (no screen):</b> put the headphones in pairing mode and hold the board's button for one second. It pairs with the closest pair by itself.
        </p>
        <p className="field-text mt-2">
          <b>Boards with a screen:</b> pair and switch headphones on the dongle itself.
        </p>
      </div>
    );
  } else if (screen.kind === "busy") {
    title = "Pico Link is open in another tab";
    body = <p className="pl-lead">Only one page can talk to the dongle at a time. Close the other tab or window, then try again.</p>;
    action = (
      <button type="button" className="field-btn field-btn--primary pl-btn-big" onClick={onConnect} data-testid="connect-retry">
        Try again
      </button>
    );
  } else if (screen.kind === "oldfw") {
    title = "This dongle needs newer firmware";
    body = (
      <p className="pl-lead">
        {version ? (
          <>
            It is running <span className="field-mono">{version}</span>, which this page is too new for.
          </>
        ) : (
          "Its firmware is older than this page."
        )}{" "}
        Updating takes about a minute and keeps your pairings.
      </p>
    );
    action = (
      <button type="button" className="field-btn field-btn--primary pl-btn-big" onClick={onInstall} data-testid="oldfw-update">
        Update firmware
      </button>
    );
  } else {
    title = "Connect your Pico Link";
    body = (
      <>
        <p className="pl-lead">
          Plug the dongle into this computer, press Connect, and pick <b>Pico Link</b> in the list your browser shows.
        </p>
        {screen.note ? (
          <p className="field-note mt-3.5" data-testid="connect-note">
            {screen.note}
          </p>
        ) : null}
      </>
    );
    action = (
      <button type="button" className="field-btn field-btn--primary pl-btn-big" onClick={onConnect} data-testid="connect-button">
        <Icon name="usb" />
        Connect
      </button>
    );
    extra = (
      <>
        <p className="field-hint mt-3.5">Music keeps playing while this page connects, and after you close it.</p>
        <ol className="pl-steps3" aria-label="How it works">
          <li>
            <span>1</span>
            <b>Plug in</b>The computer sees a sound card. No drivers.
          </li>
          <li>
            <span>2</span>
            <b>Pair headphones</b>Once, from this page.
          </li>
          <li>
            <span>3</span>
            <b>Close the page</b>The dongle reconnects by itself from then on.
          </li>
        </ol>
      </>
    );
  }

  const testid = screen.kind === "nochromium" ? "state-nochromium" : screen.kind === "busy" ? "state-busy" : screen.kind === "oldfw" ? "state-oldfw" : "state-connect";

  return (
    <div className="field" data-testid={testid}>
      <span className="pl-wordmark">Pico Link</span>
      <h1 className="pl-gate-title">{title}</h1>
      {body}
      {action ? <div className="mt-6">{action}</div> : null}
      {extra}
      <p className="pl-install">
        New, blank or unresponsive board?{" "}
        <button type="button" onClick={onInstall} className="field-btn field-btn--tertiary pl-install-link" data-testid="install-firmware">
          Install or update firmware
        </button>
      </p>
    </div>
  );
}
