import { useApp } from "../../app/appContext";
import { ControllerDownBanner } from "../../app/ControllerDownBanner";
import { PageHead } from "../../components/ui/PageHead";
import { HomeStack } from "./HomeStack";
import { HomeStatus } from "./HomeStatus";
import "./home.css";

/** Home: "is it working, and how well?" */
export function HomePage() {
  const { session, text, library, radio, navigate, controllerDown, openWizard } = useApp();
  const onSetVoice = library?.voiceSwitchAvailable()
    ? (on: boolean) =>
        library.setVoiceMode(on).then(
          (outcome) => outcome.kind === "done",
          () => false,
        )
    : undefined;

  return (
    <div data-testid="home-page">
      <PageHead title="Home" hidden />
      {controllerDown ? <ControllerDownBanner onRepair={() => openWizard("banner")} /> : null}
      <HomeStatus text={text} />
      <HomeStack
        snapshotRef={session.snapshotRef}
        ballistics={session.ballistics}
        clock={session.clock}
        text={text}
        onEditFx={() => navigate("sound")}
        onSetVoice={onSetVoice}
        onOpenDevices={radio?.opsAvailable() ? () => navigate("headphones") : undefined}
      />
    </div>
  );
}
