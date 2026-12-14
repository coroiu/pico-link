import { useApp } from "../../app/appContext";
import { PageHead } from "../../components/ui/PageHead";
import { SoundProfiles } from "./SoundProfiles";
import "./sound.css";

/** Sound: "how does it sound?" */
export function SoundPage() {
  const { library } = useApp();
  if (!library) return null;
  return (
    <>
      <PageHead title="Sound" />
      <SoundProfiles library={library} />
    </>
  );
}
