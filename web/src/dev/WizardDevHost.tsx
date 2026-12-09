// DEMO: `?fake=1&wizard=1[&pkg=<s>][&esp=<s>][&nosession=1][&nousb=1][&ver=v0.2.0][&pkgRun=1][&espRun=1]` renders the update
// wizard (bead pico-link-hzhp.4, W2) against the real controllers over the fake environments. No hardware.
// pkg=idle|firmware|switching|controller|done|current|unapproved|pimoroni|failed|resume|halfwritten|repair
// esp=current|different|baud|foreign|empty|nosco|failed|nochip|recovery (add &espRun=1 to start the check)
// &nosession=1: no board session (E4 / E5-no-session / E6 / E7). &nousb=1: no WebUSB (E8). &ver=: override the board version.
import * as React from "react";
import { PackageController, type BoardContext } from "../session/packageController";
import { WizardModel, type UpdateControllers } from "../home/update/wizardModel";
import { UpdateWizard } from "../home/update/UpdateWizard";
import { useWizardView } from "../home/update/useWizardView";
import { buildFakeEspController, parseEspScenario } from "./fakeEsp";
import { buildFakePackage, parsePkgScenario } from "./fakePackage";

const NO_SESSION: BoardContext = { connected: false, espSupported: false, board: "unknown" };

interface Built { model: WizardModel; ctx: BoardContext; controllerDown: boolean; webUsb: boolean }

async function build(): Promise<Built> {
  const q = new URLSearchParams(window.location.search);
  const pkgSc = parsePkgScenario(q.get("pkg"));
  const espSc = parseEspScenario(q.get("esp"));
  const fake = await buildFakePackage(pkgSc ?? "idle");
  let controllers: UpdateControllers = { rp: fake.rp, esp: fake.esp, pkg: fake.pkg };
  if (!pkgSc && espSc) {
    const esp = await buildFakeEspController(espSc);
    let rec: { release: string; stage: "firmware" | "controller" } | null = null;
    controllers = { rp: fake.rp, esp, pkg: new PackageController(fake.rp, esp, { load: () => rec, save: (r) => void (rec = r), clear: () => void (rec = null) }) };
    if (espSc === "recovery") await esp.detectUpdaterMode();
    if (q.get("espRun") === "1") void esp.start();
  }
  if (pkgSc && q.get("pkgRun") === "1") void fake.run();
  let ctx = q.get("nosession") === "1" ? NO_SESSION : fake.ctx;
  const ver = q.get("ver");
  if (ver && ctx.connected) ctx = { ...ctx, version: ver };
  const webUsb = q.get("nousb") !== "1";
  const model = new WizardModel({ controllers, env: { ctx, controllerDown: fake.controllerDown, webUsb }, clock: () => performance.now(), onConnect: () => window.alert("Connect (dev host: no real chooser)") });
  return { model, ctx, controllerDown: fake.controllerDown, webUsb };
}

function Host({ b }: { b: Built }) {
  const view = useWizardView(b.model, { ctx: b.ctx, controllerDown: b.controllerDown, webUsb: b.webUsb });
  React.useEffect(() => {
    // The dev entry is an explicit open; scenarios that auto-open do so through the model's edge.
    b.model.open("settings");
  }, [b.model]);
  return <UpdateWizard view={view} dispatch={(id, arg) => b.model.dispatch(id, arg)} />;
}

export default function WizardDevHost() {
  const [b, setB] = React.useState<Built | null>(null);
  React.useEffect(() => {
    let live = true;
    let built: Built | null = null;
    void build().then((x) => {
      built = x;
      if (live) setB(x);
    });
    return () => {
      live = false;
      built?.model.dispose();
    };
  }, []);
  return b ? (
    <div className="mb-6" data-testid="wizard-dev-host">
      <Host b={b} />
    </div>
  ) : null;
}
