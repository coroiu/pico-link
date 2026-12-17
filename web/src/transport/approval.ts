// The BLE-local APPROVAL frame (firmware `PL_CFG_REQ_BLE_APPROVAL`, design
// `.planning/design/2026-12-17-phone-pairing-approval-gate.md` section 4): request byte 0x40, IN, wValue 0 status / 1 request /
// 2 cancel, an 8-byte reply. A bonded phone the dongle has not approved may send nothing else.

export const REQ_BLE_APPROVAL = 0x40;
export const APPROVAL_STATUS = 0;
export const APPROVAL_REQUEST = 1;
export const APPROVAL_CANCEL = 2;
export const APPROVAL_REPLY_LEN = 8;
/** Reply flag bit 0: the dongle has no screen, so the approval is a press of its button. */
const APPROVAL_FLAG_HEADLESS = 0x01;

/** Firmware `pl_ble_apr_state_t`, in order. */
export const APPROVAL_STATES = ["approved", "idle", "pending", "declined", "timedOut", "cooldown", "off", "full"] as const;
export type ApprovalState = (typeof APPROVAL_STATES)[number];

export interface ApprovalStatus {
  state: ApprovalState;
  headless: boolean;
  /** While pending: the time left in the dongle's hold, ms. */
  remainingMs: number;
  /** The latest request generation the dongle handed out. */
  gen: number;
  /** While in cooldown: seconds left; 0 when the dongle does not say. */
  cooldownS: number;
}

/** Decodes the 8-byte reply. Null when it is too short or the state is unknown. */
export function decodeApprovalStatus(payload: Uint8Array): ApprovalStatus | null {
  if (payload.length < APPROVAL_REPLY_LEN) return null;
  const state = APPROVAL_STATES[payload[0]];
  if (!state) return null;
  return {
    state,
    headless: (payload[1] & APPROVAL_FLAG_HEADLESS) !== 0,
    remainingMs: payload[2] | (payload[3] << 8),
    gen: payload[4],
    cooldownS: payload[5] | (payload[6] << 8),
  };
}

/**
 * What the pairing dialog shows. `phone`: the phone's own pairing prompt is up. `ask`: paired but not approved, nothing
 * requested. `waiting`: the dongle is holding a request for a person to answer. `dropped`: the dongle closed the link.
 */
export type PairStage = "connecting" | "phone" | "ask" | "waiting" | "declined" | "timedOut" | "cancelled" | "cooldown" | "off" | "dropped";

export interface PairView {
  stage: PairStage;
  /** The dongle has no screen: the answer is a press of its button, not Allow on the screen. */
  headless: boolean;
  /** `waiting`: whole seconds left in the dongle's hold, rounded up. */
  secondsLeft: number;
  /** `cooldown`: seconds until the dongle takes requests again, or null when it did not say. */
  cooldownS: number | null;
}

/** The stage a status reading shows, or null when the phone is approved (no dialog). `cancelled`: this page sent the cancel. */
export function stageOf(status: ApprovalStatus, cancelled: boolean): PairStage | null {
  switch (status.state) {
    case "approved":
      return null;
    case "pending":
      return "waiting";
    case "idle":
      return cancelled ? "cancelled" : "ask";
    case "declined":
      return "declined";
    case "timedOut":
      return "timedOut";
    case "cooldown":
      return "cooldown";
    case "off":
      return "off";
    case "full":
      return "ask"; // wire value 7 is reserved: a full set of phones no longer refuses (the approval replaces the oldest)
  }
}

export function viewOf(status: ApprovalStatus, cancelled: boolean): PairView | null {
  const stage = stageOf(status, cancelled);
  if (!stage) return null;
  return {
    stage,
    headless: status.headless,
    secondsLeft: stage === "waiting" ? Math.max(1, Math.ceil(status.remainingMs / 1000)) : 0,
    cooldownS: stage === "cooldown" && status.cooldownS > 0 ? status.cooldownS : null,
  };
}

/** The page asked the transport to give up (the dialog's Close): not a failure to report. */
export class BleAbortedError extends Error {
  constructor() {
    super("the Bluetooth connect was closed from the page");
  }
}
