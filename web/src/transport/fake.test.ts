import { describe, expect, it } from "vitest";
import { FakeTransport } from "./fake";
import { decodeDeviceInfo } from "../proto/info";
import { decodeHomeSnapshot, emptyHomeSnapshot, TELEMETRY_PAGE_HOME } from "../proto/telemetry";
import { encodeSetPhoneControlRequest, decodeOpStatus, OpError } from "../proto/ops";
import { PL_CFG_REQ_GET_INFO, PL_CFG_REQ_GET_OP_STATUS, PL_CFG_REQ_GET_TELEMETRY, PL_CFG_REQ_HOST_OP, TransportError } from "./types";

function toBytes(view: DataView): Uint8Array {
  return new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
}

describe("FakeTransport", () => {
  it("answers GET_INFO with a decodable reply once opened", async () => {
    const transport = new FakeTransport();
    await transport.open();
    const view = await transport.controlIn(PL_CFG_REQ_GET_INFO, 0, 64);
    const info = decodeDeviceInfo(toBytes(view));
    expect(info).not.toBeNull();
    expect(info!.telemetryProto).toBe(1);
  });

  it("answers GET_TELEMETRY page 0 with the scripted snapshot", async () => {
    const snapshot = { ...emptyHomeSnapshot(), snapSeq: 7, linkConnected: true };
    const transport = new FakeTransport({ snapshot: () => snapshot });
    await transport.open();
    const view = await transport.controlIn(PL_CFG_REQ_GET_TELEMETRY, TELEMETRY_PAGE_HOME, 256);
    expect(decodeHomeSnapshot(toBytes(view))).toEqual(snapshot);
  });

  it("rejects any request before open()", async () => {
    const transport = new FakeTransport();
    await expect(transport.controlIn(PL_CFG_REQ_GET_INFO, 0, 64)).rejects.toBeInstanceOf(TransportError);
  });

  it("simulates a stall on every request when configured", async () => {
    const transport = new FakeTransport({ stalled: true });
    await transport.open();
    await expect(transport.controlIn(PL_CFG_REQ_GET_INFO, 0, 64)).rejects.toBeInstanceOf(TransportError);
    transport.setStalled(false);
    await expect(transport.controlIn(PL_CFG_REQ_GET_INFO, 0, 64)).resolves.toBeDefined();
  });

  it("fires registered disconnect callbacks on simulateDisconnect", async () => {
    const transport = new FakeTransport();
    await transport.open();
    let fired = false;
    transport.onDisconnect(() => {
      fired = true;
    });
    transport.simulateDisconnect();
    expect(fired).toBe(true);
    await expect(transport.controlIn(PL_CFG_REQ_GET_INFO, 0, 64)).rejects.toBeInstanceOf(TransportError);
  });

  it("throws for an unscripted bRequest", async () => {
    const transport = new FakeTransport();
    await transport.open();
    await expect(transport.controlIn(0x99, 0, 64)).rejects.toBeInstanceOf(TransportError);
  });

  it("reports Phone control in GET_INFO v11 and takes op 31 (sets the flag, drops a pending ask when turned Off)", async () => {
    const transport = new FakeTransport({ enableLibrary: true, phoneControl: { enabled: true, confirmPending: true } });
    await transport.open();
    const read = async () => decodeDeviceInfo(toBytes(await transport.controlIn(PL_CFG_REQ_GET_INFO, 0, 256)))!;
    let info = await read();
    expect(info.infoVer).toBe(11);
    expect(info.phoneControl).toEqual({ enabled: true, confirmPending: true });
    expect((info.v2!.opMask >>> 31) & 1).toBe(1);
    await transport.controlOut(PL_CFG_REQ_HOST_OP, 0, encodeSetPhoneControlRequest(1, false));
    const status = decodeOpStatus(toBytes(await transport.controlIn(PL_CFG_REQ_GET_OP_STATUS, 0, 256)))!;
    expect(status.error).toBe(0);
    info = await read();
    expect(info.phoneControl).toEqual({ enabled: false, confirmPending: false });
    // Without the option the op is unknown.
    const plain = new FakeTransport({ enableLibrary: true });
    await plain.open();
    await plain.controlOut(PL_CFG_REQ_HOST_OP, 0, encodeSetPhoneControlRequest(2, true));
    expect(decodeOpStatus(toBytes(await plain.controlIn(PL_CFG_REQ_GET_OP_STATUS, 0, 256)))!.error).toBe(OpError.UnknownOp);
  });
});
