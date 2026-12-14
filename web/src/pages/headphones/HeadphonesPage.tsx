import { useApp } from "../../app/appContext";
import { ControllerDownBanner } from "../../app/ControllerDownBanner";
import { PageHead } from "../../components/ui/PageHead";
import { HeadphonesList } from "./HeadphonesList";
import { DEVICES_COPY as C } from "./devicesCopy";
import "./headphones.css";

/** Headphones: "which pairs, and how does each behave?" */
export function HeadphonesPage() {
  const { radio, library, controllerDown, openWizard } = useApp();
  return (
    <>
      <PageHead title={C.title} />
      {controllerDown ? <ControllerDownBanner onRepair={() => openWizard("banner")} /> : null}
      {radio && library ? <HeadphonesList radio={radio} library={library} /> : null}
    </>
  );
}
