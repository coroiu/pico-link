// One `HOST_OP` (0x06) sequencer per `Session`, shared by every controller that
// sends ops (`library.ts`, `radio.ts`): the device has one status slot and one
// `seq` space, so two private counters could each read the other's completion
// as their own. Design section 4 of
// `.planning/design/2026-09-27-iface6-eq-management-protocol.md`.
import { BleRefusedError } from "../transport/ble";
import type { Session } from "./session";
import { decodeOpStatus } from "../proto/ops";
import type { OpStatus } from "../proto/ops";
import { PL_CFG_REQ_GET_OP_STATUS, PL_CFG_REQ_HOST_OP } from "../transport/types";

export interface HostOpTiming {
  opStatusPollMs: number;
  opStatusTimeoutMs: number;
  now: () => number;
  /**
   * Keep trying a stalled request for this long (the dongle stalls everything while it searches). A stalled
   * HOST_OP never reached it, so sending it again is safe. Default 0: the first error rejects.
   */
  stallToleranceMs?: number;
}

interface Channel {
  nextSeq: number | null;
  seqInit: Promise<void> | null;
}

const channels = new WeakMap<Session, Channel>();

function channelFor(session: Session): Channel {
  let channel = channels.get(session);
  if (!channel) {
    channel = { nextSeq: null, seqInit: null };
    channels.set(session, channel);
  }
  return channel;
}

async function readStatus(session: Session): Promise<OpStatus | null> {
  const view = await session.transport.controlIn(PL_CFG_REQ_GET_OP_STATUS, 0, 256);
  return decodeOpStatus(new Uint8Array(view.buffer, view.byteOffset, view.byteLength));
}

/** On session start the page reads the status once and starts at `reply.seq + 1`, so a reload cannot match a stale completion. */
async function initSeq(session: Session, channel: Channel): Promise<void> {
  if (channel.nextSeq !== null) return;
  channel.seqInit ??= session
    .enqueueCommand(async () => {
      channel.nextSeq = (((await readStatus(session))?.seq ?? 0) + 1) & 0xff;
    })
    .catch(() => {
      channel.nextSeq = 1;
    });
  await channel.seqInit;
}

/** Sends one `HOST_OP` and polls `GET_OP_STATUS` until the reply for this `seq` and `op` arrives. Transport errors reject once `stallToleranceMs` is spent. */
export async function sendHostOp(session: Session, op: number, build: (seq: number) => Uint8Array, timing: HostOpTiming): Promise<OpStatus | "timeout"> {
  const channel = channelFor(session);
  await initSeq(session, channel);
  const seq = channel.nextSeq!;
  channel.nextSeq = (seq + 1) & 0xff;

  return session.enqueueCommand(async () => {
    const started = timing.now();
    const pause = () => new Promise((resolve) => setTimeout(resolve, timing.opStatusPollMs));
    /** Rethrows unless the error can still be a passing stall. */
    const tolerate = async (error: unknown) => {
      // A refusal is the dongle's answer, not a stall: retrying it for the tolerance window only delays the message.
      if (error instanceof BleRefusedError) throw error;
      if (session.statusStore.getSnapshot().phase !== "ready" || timing.now() - started >= (timing.stallToleranceMs ?? 0)) throw error;
      await pause();
    };
    const request = build(seq);
    for (;;) {
      try {
        await session.transport.controlOut(PL_CFG_REQ_HOST_OP, 0, request);
        break;
      } catch (error) {
        await tolerate(error);
      }
    }
    let deadline = timing.now() + timing.opStatusTimeoutMs;
    for (;;) {
      let status: OpStatus | null;
      try {
        status = await readStatus(session);
      } catch (error) {
        await tolerate(error);
        deadline = timing.now() + timing.opStatusTimeoutMs;
        continue;
      }
      if (status && status.seq === seq && status.op === op && status.state !== "none") return status;
      if (timing.now() >= deadline) return "timeout" as const;
      await pause();
    }
  });
}
