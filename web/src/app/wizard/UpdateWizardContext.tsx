// WizardModel + context for CompanionApp (bead pico-link-hzhp.5, W3; design viewmodel doc sec 4). `useUpdateWizardModel`
// builds one model per controller triple, binds it to the env the page supplies each render, and returns the value
// CompanionApp renders from and provides to its subtree. The wizard is a full-page view: `visible` replaces `<main>`.
import * as React from "react";
import type { BoardContext } from "../../session/packageController";
import { useWizardView } from "./useWizardView";
import { WizardModel, type UpdateControllers } from "./wizardModel";
import type { WizardActionArg, WizardActionId, WizardIntent, WizardView } from "./wizardTypes";

export interface UpdateWizardValue {
  view: WizardView;
  /** The wizard replaces the page body (auto-opened, opened by an entry point, or mid-flow). */
  visible: boolean;
  /** Tabs locked, no Close. */
  busy: boolean;
  open: (from: WizardIntent["from"]) => void;
  /** Leaves the wizard from a tab click: closes a plan, finishes a result, resets a clean failure. A busy wizard is not left. */
  leave: () => void;
  dispatch: (id: WizardActionId, arg?: WizardActionArg) => void | Promise<void>;
  /** A .uf2 chosen in the wizard's picker. */
  loadFile: (file: File) => void;
  model: WizardModel;
}

export const UpdateWizardContext = React.createContext<UpdateWizardValue | null>(null);
export const useUpdateWizard = (): UpdateWizardValue | null => React.useContext(UpdateWizardContext);

interface Opts {
  controllers: UpdateControllers;
  ctx: BoardContext;
  controllerDown: boolean;
  webUsb: boolean;
  /** The session is Bluetooth: the wizard shows the connect-with-USB message instead of updating. */
  usbOnly?: boolean;
  /** Opens the WebUSB chooser for a normal session (CompanionApp's onConnect). Read through a ref: no remount when it changes. */
  onConnect: () => void;
  /** Dev (`?wizard=1`): open the wizard once on mount instead of waiting for an entry point. */
  openOnMount?: boolean;
  /** A session just became ready: refresh the release list so a later chooser click is not preceded by a network await. */
  sessionReady: boolean;
}

export function useUpdateWizardModel({ controllers, ctx, controllerDown, webUsb, usbOnly = false, onConnect, openOnMount, sessionReady }: Opts): UpdateWizardValue {
  const connectRef = React.useRef(onConnect);
  connectRef.current = onConnect;
  const envRef = React.useRef({ ctx, controllerDown, webUsb, usbOnly });
  envRef.current = { ctx, controllerDown, webUsb, usbOnly };
  const model = React.useMemo(
    () => new WizardModel({ controllers, env: envRef.current, clock: () => performance.now(), onConnect: () => connectRef.current() }),
    [controllers],
  );
  // Dispose on unmount and when the triple is replaced; `attach` makes a StrictMode remount start again.
  React.useEffect(() => {
    model.attach();
    return () => model.dispose();
  }, [model]);
  const view = useWizardView(model, { ctx, controllerDown, webUsb, usbOnly });

  React.useEffect(() => {
    if (openOnMount) model.open("settings");
  }, [model, openOnMount]);
  React.useEffect(() => {
    if (sessionReady) model.onSessionReady();
  }, [model, sessionReady]);

  return React.useMemo<UpdateWizardValue>(() => {
    const visible = view.screen.kind !== "hidden";
    return {
      view,
      visible,
      busy: view.busy,
      open: (from) => model.open(from),
      leave: () => {
        if (view.busy) return;
        void model.dispatch(view.screen.kind === "result" || view.screen.kind === "fileReady" ? "done" : "close");
      },
      dispatch: (id, arg) => model.dispatch(id, arg),
      loadFile: (file) => void file.arrayBuffer().then((b) => model.loadFile(file.name, new Uint8Array(b))),
      model,
    };
  }, [view, model]);
}
