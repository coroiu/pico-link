import { useApp } from "../../app/appContext";
import { ControllerDownBanner } from "../../app/ControllerDownBanner";
import { DevicesTab } from "./DevicesTab";
import "./headphones.css";

/** Headphones: "which pairs, and how does each behave?" */
export function HeadphonesPage() {
  const { radio, library, text, controllerDown, openWizard } = useApp();
  return (
    <>
      {controllerDown ? <ControllerDownBanner onRepair={() => openWizard("banner")} /> : null}
      {radio && library ? <DevicesTab radio={radio} library={library} text={text} onUpdate={() => openWizard("connect")} /> : null}
    </>
  );
}
