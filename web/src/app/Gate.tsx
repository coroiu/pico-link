// The screens before there is a usable link: connect, chooser cancelled, unsupported browser, open elsewhere,
// firmware too old. The blank-board install entry is on every one of them.
import type * as React from "react";
import { Icon } from "../components/Icon";
import type { EnvScreen } from "./envState";
import type { BleIssue } from "../session/bleSession";
import "./shell.css";

/** Which connect is under way and how far it got. Null or absent when nothing is. */
export interface ConnectProgress {
  via: "usb" | "ble";
  step: "choosing" | "connecting" | "reconnecting" | "confirming";
  /** With `confirming`: the dongle has no screen, so the confirm is a press of its button. */
  headless?: boolean;
}

/** One short line per step. */
export function connectProgressNote(p: ConnectProgress): string {
  if (p.step === "choosing") return "Pick Pico Link in your browser's list.";
  if (p.step === "reconnecting") return "Reconnecting to the dongle.";
  if (p.step === "confirming") return p.headless ? "Tap Pair on your phone, then press the button on the dongle within 15 seconds." : "Tap Pair on your phone, then choose Allow on the dongle's screen within 15 seconds.";
  return p.via === "ble" ? "Connecting. Accept the pairing request if one appears. This is slower while music plays." : "Connecting to the dongle.";
}

interface GateProps {
  /** A connect is under way: the pressed button shows a spinner and both are disabled. */
  progress?: ConnectProgress | null;
  screen: Exclude<EnvScreen, { kind: "home" }>;
  onConnect: () => void;
  /** Opens the firmware installer / updater. */
  onInstall: () => void;
  /** The firmware version the board reported, if it got that far. */
  version?: string;
  /** Present when the browser has Web Bluetooth: offers the phone path. */
  onConnectBle?: () => void;
  /** Why the last Bluetooth attempt did not work. */
  bleIssue?: BleIssue | null;
  /** The browser has WebUSB. False on a phone browser, where Bluetooth is the only way in. */
  usbSupported?: boolean;
}

/** What to tell the user when a Bluetooth connect attempt did not reach the dongle. */
export function bleIssueNote(issue: BleIssue): string {
  switch (issue.kind) {
    case "needsAllow":
      if (issue.reason === "full") return "The dongle already has 4 phones paired. Forget one first.";
      return issue.reason === "cooldown" ? "The dongle isn't taking new phones right now. Wait a minute or more, then try again." : "This dongle's firmware is too old to pair from a phone. Update it over USB.";
    case "declined":
      return issue.headless ? "The dongle didn't give this phone access. Try again, and press the dongle's button within 15 seconds." : "The dongle didn't give this phone access. Try again, and choose Allow within 15 seconds.";
    case "phoneControlOff":
      return issue.headless ? "Phone control is off, so this phone disconnected. Turn it on from a computer over USB." : "Phone control is off, so this phone disconnected. Turn it on in the dongle's Settings or from a computer over USB.";
    case "security":
      return "Pairing with the dongle did not finish. Try again and accept the pairing request if one appears.";
    case "incompatible":
      return "This page and the dongle's Bluetooth control do not match. Update the dongle over USB.";
    case "failed":
      return "Could not reach the dongle over Bluetooth. Is it powered and in range?";
  }
}

export function Gate({ screen, onConnect, onInstall, version, onConnectBle, bleIssue, usbSupported = true, progress = null }: GateProps) {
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
        <p className="pl-lead mt-3" data-testid="nochromium-phone">
          On a phone, use Chrome on Android, which can also control the dongle over Bluetooth. On an iPhone or iPad, Bluefy does; that is not tested.
        </p>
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
        {usbSupported ? (
          <p className="pl-lead">
            Plug the dongle into this computer, press Connect, and pick <b>Pico Link</b> in the list your browser shows.
          </p>
        ) : (
          <>
            <p className="pl-lead" data-testid="connect-ble-lead">
              Tap <b>Connect over Bluetooth</b> and pick <b>Pico Link</b> in the list. The first time, your phone asks to pair. Tap Pair, then confirm on the dongle.
            </p>
            <p className="field-hint mt-2" data-testid="connect-ble-not-in-list">
              Not in the list? Phone control may be off. Turn it on from a computer over USB, or in Settings if the dongle has a screen.
            </p>
          </>
        )}
        {screen.note ? (
          <p className="field-note mt-3.5" data-testid="connect-note">
            {screen.note}
          </p>
        ) : null}
        {progress ? (
          <p className="pl-connecting mt-3.5" role="status" data-testid="connect-progress">
            {connectProgressNote(progress)}
          </p>
        ) : null}
        {bleIssue && !progress ? (
          <p className="field-note mt-3.5" role="alert" data-testid="ble-issue">
            {bleIssueNote(bleIssue)}
          </p>
        ) : null}
      </>
    );
    action = (
      <div className="field-actions pl-gate-actions">
        {usbSupported ? (
          <button type="button" className="field-btn field-btn--primary pl-btn-big" onClick={onConnect} disabled={progress !== null && progress.step !== "reconnecting"} aria-busy={progress?.via === "usb"} data-testid="connect-button">
            {progress?.via === "usb" ? <span className="pl-spinner" aria-hidden="true" /> : <Icon name="usb" />}
            Connect
          </button>
        ) : null}
        {onConnectBle ? (
          <button type="button" className={usbSupported ? "field-btn field-btn--secondary pl-btn-big" : "field-btn field-btn--primary pl-btn-big"} onClick={onConnectBle} disabled={progress !== null} aria-busy={progress?.via === "ble"} data-testid="connect-ble-button">
            {progress?.via === "ble" ? <span className="pl-spinner" aria-hidden="true" /> : null}
            Connect over Bluetooth
          </button>
        ) : null}
      </div>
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
