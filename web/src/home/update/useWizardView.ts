// React binding for the WizardModel (bead pico-link-hzhp.4, W2): the existing `useStore` pattern, no new mechanism.
import * as React from "react";
import { useStore } from "../../session/store";
import type { WizardEnv, WizardModel } from "./wizardModel";
import type { WizardView } from "./wizardTypes";

export function useWizardView(model: WizardModel, env: WizardEnv): WizardView {
  model.setEnv(env);
  const { pkg, rp, esp } = model.controllers;
  const envKey = JSON.stringify(env);
  const deps = [useStore(pkg.state), useStore(rp.state), useStore(rp.latest), useStore(esp.state), useStore(model.intent), useStore(model.release), useStore(model.tick), envKey];
  // The snapshots above ARE the dependencies of the composed view.
  const view = React.useMemo(() => model.compose(), [model, ...deps]);
  React.useEffect(() => model.syncEdge(), [model, envKey]);
  return view;
}
