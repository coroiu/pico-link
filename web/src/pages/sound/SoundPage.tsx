import { useApp } from "../../app/appContext";
import { PageHead } from "../../components/ui/PageHead";
import { EffectsTab } from "./EffectsTab";
import "./sound.css";

/** Sound: "how does it sound?" */
export function SoundPage() {
  const { library } = useApp();
  if (!library) return null;
  const connectedAddr = library.store.getSnapshot().snapshot?.devices.find((d) => d.connected)?.addr ?? null;
  return (
    <>
      <PageHead title="Sound" />
      <EffectsTab library={library} connectedAddr={connectedAddr} />
    </>
  );
}
