// DEMO / test seam: the fake controller triples behind `?fake=1&pkg=<s>` and `?fake=1&esp=<s>` (beads pico-link-zj1c.17/.20,
// moved here by pico-link-hzhp.5). Real controllers over fake environments; no hardware. Only `useUpdateControllers`
// imports this (dynamically, so the fake ESP32 and its images stay out of the main bundle).
import { PackageController, type BoardContext } from "../session/packageController";
import type { UpdateController } from "../session/updateController";
import type { UpdateControllers } from "../home/update/wizardModel";
import { buildFakeEspController, parseEspScenario } from "./fakeEsp";
import { buildFakePackage, parsePkgScenario } from "./fakePackage";

export interface FakeControllers {
  controllers: UpdateControllers;
  /** The board context the scenario is about; null = use the page's own (the golden fake session's). */
  ctx: BoardContext | null;
  /** The device reports its Bluetooth controller as not responding (`pkg=repair`). */
  controllerDown: boolean;
}

/**
 * `?pkg=<scenario>[&pkgRun=1]`: the whole-package fake (all scenarios keep their meaning).
 * `?esp=<scenario>[&espRun=1]`: the real `rp`, the fake ESP32, and a package controller over memory storage.
 * Neither: null (the real controllers are used).
 */
export async function buildFakeControllers(q: URLSearchParams, realRp: UpdateController): Promise<FakeControllers | null> {
  const pkgSc = parsePkgScenario(q.get("pkg"));
  const espSc = parseEspScenario(q.get("esp"));
  if (pkgSc) {
    const f = await buildFakePackage(pkgSc);
    if (q.get("pkgRun") === "1") void f.run();
    return { controllers: { rp: f.rp, esp: f.esp, pkg: f.pkg }, ctx: f.ctx, controllerDown: f.controllerDown };
  }
  if (espSc) {
    const esp = await buildFakeEspController(espSc);
    let rec: { release: string; stage: "firmware" | "controller" } | null = null;
    const pkg = new PackageController(realRp, esp, { load: () => rec, save: (r) => void (rec = r), clear: () => void (rec = null) });
    // "recovery": the board is already in updater mode; found the same way the page finds it on load.
    if (espSc === "recovery") await esp.detectUpdaterMode();
    if (q.get("espRun") === "1") void esp.start();
    return { controllers: { rp: realRp, esp, pkg }, ctx: null, controllerDown: false };
  }
  return null;
}
