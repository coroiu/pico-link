import * as React from "react";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/Dialog";

export type ProfileModal =
  | { kind: "unsavedSwitch"; targetId: number | "new" | "flat" }
  | { kind: "deleteConfirm"; usedByNames: string[] }
  | { kind: "importReplace"; collidesWithId: number; copyName: string; blob: Uint8Array }
  | { kind: "new" };

interface ProfileDialogsProps {
  modal: ProfileModal;
  name: string;
  /** Whether Replace keeps a mic boost worth mentioning. */
  micBoost: boolean;
  onClose: () => void;
  onDiscard: (target: number | "new" | "flat") => void;
  onSaveFirst: (target: number | "new" | "flat") => void;
  onDelete: () => void;
  onImportCopy: (copyName: string, blob: Uint8Array) => void;
  onImportReplace: (collidesWithId: number, blob: Uint8Array) => void;
  onFlat: () => void;
  onChooseFile: () => void;
  onPasted: (text: string) => void;
}

const TITLE_ID = "profile-dialog-title";

function Title({ children }: { children: React.ReactNode }) {
  return (
    <h2 id={TITLE_ID} className="field-section mb-2">
      {children}
    </h2>
  );
}

const Actions = ({ children }: { children: React.ReactNode }) => <div className="mt-4 flex flex-wrap justify-end gap-2">{children}</div>;

export function ProfileDialogs(props: ProfileDialogsProps) {
  const { modal, name, onClose } = props;
  const [pasted, setPasted] = React.useState("");
  return (
    // Keyed by kind: each dialog mounts afresh, so focus lands on its own control.
    <Dialog key={modal.kind} labelledBy={TITLE_ID} onClose={onClose} data-testid="profile-dialog">
      {modal.kind === "unsavedSwitch" ? (
        <>
          <Title>Unsaved changes</Title>
          <p className="field-text">Save &quot;{name}&quot; before opening another profile?</p>
          <Actions>
            <Button variant="outline" onClick={() => props.onDiscard(modal.targetId)}>
              Discard
            </Button>
            <Button onClick={() => props.onSaveFirst(modal.targetId)} data-autofocus>
              Save
            </Button>
          </Actions>
        </>
      ) : null}
      {modal.kind === "deleteConfirm" ? (
        <>
          <Title>Delete {name}?</Title>
          <p className="field-text">{modal.usedByNames.length ? `${modal.usedByNames.join(" and ")} will go back to flat sound.` : "No headphones use it."} This cannot be undone.</p>
          <Actions>
            <Button variant="outline" onClick={onClose} data-autofocus>
              Keep
            </Button>
            <Button variant="outline" className="pl-btn--danger" onClick={props.onDelete}>
              Delete
            </Button>
          </Actions>
        </>
      ) : null}
      {modal.kind === "importReplace" ? (
        <>
          <Title>Replace this profile?</Title>
          <p className="field-text">An imported profile with this name exists. Replacing keeps its place, its crossfeed{props.micBoost ? ", its mic boost" : ""} and every headphone that uses it.</p>
          <Actions>
            <Button variant="outline" onClick={() => props.onImportCopy(modal.copyName, modal.blob)}>
              Import as copy
            </Button>
            <Button onClick={() => props.onImportReplace(modal.collidesWithId, modal.blob)} data-autofocus>
              Replace
            </Button>
          </Actions>
        </>
      ) : null}
      {modal.kind === "new" ? (
        <>
          <Title>New sound profile</Title>
          <Button variant="outline" className="w-full" onClick={props.onFlat} data-autofocus>
            Start flat and shape it yourself
          </Button>
          <label htmlFor="profile-paste" className="field-text mt-4 mb-2 block">
            Or paste an AutoEq / Equalizer APO parametric preset
          </label>
          <textarea
            id="profile-paste"
            className="field-input field-mono h-40 w-full p-2 text-[13px]"
            value={pasted}
            onChange={(e) => setPasted(e.target.value)}
            placeholder={"Preamp: -5.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.1 dB Q 0.70"}
            data-testid="paste-textarea"
          />
          <p className="field-hint mt-1.5">Up to 10 filters. A ParametricEQ.txt file can also be dropped anywhere on this page.</p>
          <Actions>
            <Button variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="outline" onClick={props.onChooseFile}>
              Choose a file…
            </Button>
            <Button disabled={!pasted.trim()} onClick={() => props.onPasted(pasted)} data-testid="paste-submit">
              Import pasted text
            </Button>
          </Actions>
        </>
      ) : null}
    </Dialog>
  );
}
