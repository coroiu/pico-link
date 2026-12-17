import * as React from "react";
import { Alert } from "../../components/ui/Alert";
import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/Card";
import { useToast } from "../../components/ui/toastContext";
import { useIsCompact } from "../../lib/useIsCompact";
import { decodePresetBlob, MAX_BANDS, type Band, type Preset } from "../../proto/library";
import { decodeParseApoResult } from "../../proto/ops";
import type { LibraryController, OpOutcome, SaveOutcome } from "../../session/library";
import { checkName, uniqueName } from "./bandOps";
import { describeOpError, deriveImportBaseName, planImport } from "./importFlow";
import { freqHzToWire } from "./math";
import { ProfileDialogs, type ProfileModal } from "./ProfileDialogs";
import { ProfileEditor } from "./ProfileEditor";
import { ProfileList } from "./ProfileList";

/** Below this width the page is list, then detail (`sound.css` has no say: the editor is not mounted behind the list). */
const TWO_PANE_MIN = 981;

const DEFAULT_BANDS: Band[] = [
  { kind: "lowShelf", freqHalfHz: freqHzToWire(100), gainCdb: 0, qMilli: 700 },
  { kind: "peak", freqHalfHz: freqHzToWire(250), gainCdb: 0, qMilli: 1410 },
  { kind: "peak", freqHalfHz: freqHzToWire(1000), gainCdb: 0, qMilli: 1410 },
  { kind: "peak", freqHalfHz: freqHzToWire(4000), gainCdb: 0, qMilli: 1410 },
  { kind: "highShelf", freqHalfHz: freqHzToWire(8000), gainCdb: 0, qMilli: 700 },
];

function clonePreset(p: Preset): Preset {
  return { ...p, bands: p.bands.map((b) => ({ ...b })) };
}

function describeOutcome(outcome: Exclude<OpOutcome, { kind: "done" }> | Exclude<SaveOutcome, { kind: "queued" }>): string {
  switch (outcome.kind) {
    case "conflict":
      return "This profile was changed elsewhere first.";
    case "editorOpen":
      return "The device's own editor is open. Close it there first.";
    case "timeout":
      return "The dongle didn't respond in time.";
    case "unavailable":
      return "This firmware doesn't support editing sound profiles yet.";
    case "rejected":
      return describeOpError(outcome.error);
    default:
      return "Something went wrong.";
  }
}

/**
 * Sound profiles (design of record: `.planning/design/2026-12-14-web-redesign.md`): the profiles on the dongle
 * beside the open one, or list then detail on a narrow screen. Owns the draft, the live preview and every write.
 */
export function SoundProfiles({ library }: { library: LibraryController }) {
  const toast = useToast();
  const [libraryState, setLibraryState] = React.useState(library.store.getSnapshot());
  React.useEffect(() => {
    setLibraryState(library.store.getSnapshot());
    return library.store.subscribe(() => setLibraryState(library.store.getSnapshot()));
  }, [library]);

  const opsOk = library.opsAvailable();
  const micBoostOk = library.micBoostAvailable();
  const snapshot = libraryState.snapshot;
  const effects = snapshot?.effects ?? [];
  const devices = snapshot?.devices ?? [];
  const maxEffects = snapshot?.maxEffects ?? 8;

  const [selectedId, setSelectedId] = React.useState<number | null>(null);
  const [isNew, setIsNew] = React.useState(false);
  const [draft, setDraft] = React.useState<Preset | null>(null);
  const [baseline, setBaseline] = React.useState<Preset | null>(null);
  const [dirty, setDirty] = React.useState(false);
  const [bypass, setBypass] = React.useState(false);
  const [live, setLive] = React.useState(true);
  const [selectedBand, setSelectedBand] = React.useState(0);
  const [saving, setSaving] = React.useState(false);
  const [saveMsg, setSaveMsg] = React.useState<string | null>(null);
  const [error, setError] = React.useState<string | null>(null);
  const [errorKind, setErrorKind] = React.useState<"conflict" | null>(null);
  const [modal, setModal] = React.useState<ProfileModal | null>(null);
  const [dropActive, setDropActive] = React.useState(false);
  const [detailOpen, setDetailOpen] = React.useState(false);
  const loadedIdRef = React.useRef<number | null>(null);
  const fileInputRef = React.useRef<HTMLInputElement | null>(null);

  const compact = useIsCompact(TWO_PANE_MIN);
  const editorShown = !compact || detailOpen;

  const connectedDevice = devices.find((d) => d.connected) ?? null;
  // A delete does not refresh the library, so the snapshot may still list it.
  const [deletedId, setDeletedId] = React.useState<number | null>(null);
  const selectable = effects.filter((e) => e.id !== deletedId);
  // Once the library has dropped it, forget it: the id may be handed out again.
  React.useEffect(() => {
    if (deletedId !== null && snapshot && !snapshot.effects.some((e) => e.id === deletedId)) setDeletedId(null);
  }, [snapshot, deletedId]);
  // The connected headphone's effect, unless it is Off or no longer exists.
  const activeEffectId = selectable.find((e) => e.id === connectedDevice?.presetId)?.id;
  const firstEffectId = selectable[0]?.id;

  // Auto-select: the active effect, else the first. Until the user touches the
  // page the selection is provisional and follows the active effect, which may
  // arrive after the library. Losing it never moves an existing selection.
  const touchedRef = React.useRef(false);
  const markTouched = () => {
    touchedRef.current = true;
  };
  React.useEffect(() => {
    if (isNew || dirty) return;
    if (selectedId === null) {
      const target = activeEffectId ?? firstEffectId;
      if (target !== undefined) setSelectedId(target);
    } else if (!touchedRef.current && activeEffectId !== undefined && activeEffectId !== selectedId) {
      setSelectedId(activeEffectId);
    }
  }, [activeEffectId, firstEffectId, selectedId, isNew, dirty]);

  // Load/refresh the draft when the selection changes, without clobbering in-progress edits.
  React.useEffect(() => {
    if (isNew) return;
    if (selectedId === null) {
      setDraft(null);
      setBaseline(null);
      setDirty(false);
      loadedIdRef.current = null;
      return;
    }
    if (loadedIdRef.current === selectedId && draft) return;
    const effect = effects.find((e) => e.id === selectedId);
    if (!effect) return;
    loadedIdRef.current = selectedId;
    setDraft(clonePreset(effect.preset));
    setBaseline(effect.preset);
    setDirty(false);
    setBypass(false);
    setSelectedBand(0);
    setSaveMsg(null);
    setError(null);
    setErrorKind(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedId, effects, isNew]);

  // --- Live preview: an open profile plays on the connected headphones for as
  // long as its editor is on screen and "Hear it live" is on, dirty or not.
  // Edits are debounced into a single `library.previewStart`;
  // `LibraryController` owns the keepalive resend and alone decides whether a
  // send happens while the tab is hidden -- never add a send loop here.
  const previewActiveRef = React.useRef(false);

  React.useEffect(() => {
    if (!opsOk || !draft || !connectedDevice || !live || !editorShown) {
      if (previewActiveRef.current) {
        previewActiveRef.current = false;
        void library.previewEnd();
      }
      return;
    }
    const effectId = isNew || dirty ? 0 : (selectedId ?? 0);
    const timer = setTimeout(() => {
      previewActiveRef.current = true;
      void library.previewStart(effectId, draft, bypass);
    }, 100);
    return () => clearTimeout(timer);
  }, [draft, dirty, bypass, live, editorShown, selectedId, isNew, opsOk, connectedDevice, library]);

  React.useEffect(
    () => () => {
      if (previewActiveRef.current) void library.previewEnd();
    },
    [library],
  );

  // --- Focus: a new profile starts in its name; on a narrow screen, moving
  // between list and detail takes the focus along.
  const nameRef = React.useRef<HTMLInputElement | null>(null);
  const focusNameRef = React.useRef(false);
  const rootRef = React.useRef<HTMLDivElement | null>(null);
  const shownDetailRef = React.useRef(detailOpen);
  React.useEffect(() => {
    if (shownDetailRef.current === detailOpen) return;
    shownDetailRef.current = detailOpen;
    if (!compact || focusNameRef.current) return;
    rootRef.current?.querySelector<HTMLElement>(detailOpen ? "[data-testid=profile-back]" : "[aria-current=true]")?.focus();
  }, [detailOpen, compact]);
  // After the effect above, which must still see the flag.
  React.useEffect(() => {
    if (!focusNameRef.current || !nameRef.current) return;
    focusNameRef.current = false;
    nameRef.current.focus();
    nameRef.current.select();
  });

  const errorRef = React.useRef<HTMLDivElement | null>(null);
  React.useEffect(() => {
    if (error) errorRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [error]);

  const nameCheck = draft ? checkName(draft.name, effects, isNew ? null : selectedId) : null;
  const canSave = dirty && !!draft && nameCheck && !nameCheck.invalid;

  function clearMessages() {
    setError(null);
    setErrorKind(null);
    setSaveMsg(null);
  }

  /** `"new"` asks how to start one; `"flat"` starts it. */
  function requestOpen(target: number | "new" | "flat") {
    if (!isNew && target === selectedId) {
      setDetailOpen(true);
      return;
    }
    if (dirty) {
      setModal({ kind: "unsavedSwitch", targetId: target });
      return;
    }
    openTarget(target);
  }

  function openTarget(target: number | "new" | "flat") {
    clearMessages();
    if (target === "new") {
      setModal({ kind: "new" });
    } else if (target === "flat") {
      const names = effects.map((e) => e.preset.name);
      startDraft({ name: uniqueName("New profile", names), crossfeed: "off", bands: DEFAULT_BANDS.map((b) => ({ ...b })), preamp: { kind: "auto" }, eqLocked: true });
      focusNameRef.current = true;
    } else {
      setIsNew(false);
      loadedIdRef.current = null;
      setSelectedId(target);
      setDetailOpen(true);
    }
  }

  function startDraft(preset: Preset) {
    setSelectedId(null);
    setIsNew(true);
    setDraft(preset);
    setBaseline(null);
    setDirty(true);
    setBypass(false);
    setSelectedBand(0);
    setDetailOpen(true);
  }

  /** Drops the draft; the auto-select picks a saved profile again. */
  function closeDraft() {
    loadedIdRef.current = null;
    setSelectedId(null);
    setIsNew(false);
    setDraft(null);
    setBaseline(null);
    setDirty(false);
    setDetailOpen(false);
  }

  /** The editor shows what was just written, so the confirmation stays on screen. */
  function showSaved(effectId: number, preset: Preset, confirmed: boolean) {
    // Unconfirmed: reload from the next snapshot, which is the truth.
    loadedIdRef.current = confirmed ? effectId : null;
    setIsNew(false);
    setSelectedId(effectId);
    setDraft(clonePreset(preset));
    setBaseline(preset);
    setDirty(false);
    setDetailOpen(true);
    setSaveMsg(confirmed ? "Saved" : "Not confirmed yet: it may still be saving.");
    if (confirmed) toast("Saved on the dongle");
  }

  function patchDraft(patch: Partial<Preset>) {
    setDraft((prev) => (prev ? { ...prev, ...patch } : prev));
    setDirty(true);
  }

  function patchBand(index: number, patch: Partial<Band>) {
    setDraft((prev) => {
      if (!prev) return prev;
      const bands = prev.bands.map((b, i) => (i === index ? { ...b, ...patch } : b));
      return { ...prev, bands };
    });
    setDirty(true);
  }

  function addBand(freqHz: number, gainDb: number) {
    setDraft((prev) => {
      if (!prev || prev.bands.length >= MAX_BANDS) return prev;
      const band: Band = { kind: "peak", freqHalfHz: freqHzToWire(freqHz), gainCdb: Math.round(gainDb * 100), qMilli: 1410 };
      const bands = [...prev.bands, band];
      setSelectedBand(bands.length - 1);
      return { ...prev, bands };
    });
    setDirty(true);
  }

  function removeBand(index: number) {
    setDraft((prev) => {
      if (!prev) return prev;
      const bands = prev.bands.filter((_, i) => i !== index);
      setSelectedBand((s) => Math.max(0, Math.min(s, bands.length - 1)));
      return { ...prev, bands };
    });
    setDirty(true);
  }

  /** Sets both the error text and, for a `"conflict"` outcome, the kind that unlocks the Reload action. */
  function reportOutcomeError(outcome: Exclude<OpOutcome, { kind: "done" }> | Exclude<SaveOutcome, { kind: "queued" }>) {
    setError(describeOutcome(outcome));
    setErrorKind(outcome.kind === "conflict" ? "conflict" : null);
  }

  /** CONFLICT recovery: refetch the library and reset the draft to the device's current version (or close the editor if the profile no longer exists). */
  async function handleReload() {
    setError(null);
    setErrorKind(null);
    await library.refreshLibrary();
    const fresh = library.store.getSnapshot().snapshot?.effects ?? [];
    if (selectedId !== null) {
      const effect = fresh.find((e) => e.id === selectedId);
      if (effect) {
        loadedIdRef.current = selectedId;
        setDraft(clonePreset(effect.preset));
        setBaseline(effect.preset);
      } else {
        closeDraft();
      }
    }
    setDirty(false);
    setBypass(false);
  }

  async function handleSave(): Promise<boolean> {
    if (!draft || !canSave) return false;
    setSaving(true);
    clearMessages();
    const toSave: Preset = { ...draft, name: draft.name.trim(), eqLocked: true };
    const existing = isNew ? undefined : { id: selectedId!, baseSeq: effects.find((e) => e.id === selectedId)?.persistedSeq ?? 0 };
    const outcome = await library.saveEffect(toSave, existing, { deferConfirm: true });
    setSaving(false);
    if (outcome.kind !== "queued") {
      reportOutcomeError(outcome);
      return false;
    }
    // Save does not end the preview: the editor stays open, and the preview
    // effect resends with the saved id instead of the draft's 0.
    // The op ack is the answer; the persisted check finishes behind it.
    showSaved(outcome.effectId, toSave, true);
    void outcome.confirmation?.then((ok) => {
      if (!ok) setSaveMsg("Not confirmed yet: it may still be saving.");
    });
    return true;
  }

  function handleRevert() {
    clearMessages();
    if (isNew) {
      closeDraft();
      return;
    }
    if (baseline) setDraft(clonePreset(baseline));
    setDirty(false);
    setBypass(false);
  }

  function handleDuplicate() {
    if (!draft) return;
    const names = effects.map((e) => e.preset.name);
    clearMessages();
    startDraft({ ...clonePreset(draft), name: uniqueName(`${draft.name.slice(0, 13)} 2`, names), eqLocked: true });
  }

  async function doDelete() {
    if (selectedId === null) return;
    const effect = effects.find((e) => e.id === selectedId);
    const outcome = await library.deleteEffect(selectedId, effect?.persistedSeq ?? 0);
    if (outcome.kind === "done") {
      setDeletedId(selectedId);
      closeDraft();
      toast("Deleted");
    } else {
      reportOutcomeError(outcome);
    }
  }

  function handleDeleteClick() {
    if (selectedId === null) return;
    const usedByNames = devices.filter((d) => d.presetId === selectedId).map((d) => d.name);
    setModal({ kind: "deleteConfirm", usedByNames });
  }

  async function handleAssign(addr: string, effectId: number) {
    const outcome = await library.assign(addr, effectId);
    if (outcome.kind === "done") toast("Saved on the dongle");
    else reportOutcomeError(outcome);
  }

  const fullMessage = `${maxEffects} of ${maxEffects} profiles: delete one first`;

  function fail(message: string) {
    setError(message);
    setErrorKind(null);
  }

  async function runImport(text: string, filename: string) {
    if (!opsOk) return;
    clearMessages();
    const base = deriveImportBaseName(filename);
    const outcome = await library.parseApo(base, text);
    if (outcome.kind !== "done") {
      reportOutcomeError(outcome);
      return;
    }
    const result = decodeParseApoResult(outcome.status.payload);
    if (!result) {
      fail("The dongle's reply couldn't be read.");
      return;
    }
    const plan = planImport(result.collidesWith, effects.length, maxEffects, result.copyName);
    if (plan.kind === "full") {
      fail(fullMessage);
      return;
    }
    if (plan.kind === "confirmReplace") {
      setModal({ kind: "importReplace", collidesWithId: plan.collidesWithId, copyName: plan.copyName, blob: result.blob });
      return;
    }
    await commitImportedBlob(result.blob, null, null);
  }

  async function commitImportedBlob(blob: Uint8Array, overrideName: string | null, replaceId: number | null) {
    const decoded = decodePresetBlob(blob);
    // Replace keeps what an import never carries (core's import::place does
    // the same for the device's own import path).
    const replaced = effects.find((e) => e.id === replaceId)?.preset;
    const kept = replaced ? { crossfeed: replaced.crossfeed, micBoost: replaced.micBoost } : {};
    const preset: Preset = { ...decoded, ...kept, name: overrideName ?? decoded.name, eqLocked: true };
    const existing = replaceId !== null ? { id: replaceId, baseSeq: effects.find((e) => e.id === replaceId)?.persistedSeq ?? 0 } : undefined;
    const outcome = await library.saveEffect(preset, existing, { deferConfirm: true });
    if (outcome.kind === "queued") {
      setBypass(false);
      setSelectedBand(0);
      showSaved(outcome.effectId, preset, true);
      void outcome.confirmation?.then((ok) => {
        if (!ok) setSaveMsg("Not confirmed yet: it may still be saving.");
      });
    } else {
      reportOutcomeError(outcome);
    }
  }

  const onFileChosen: React.ChangeEventHandler<HTMLInputElement> = async (e) => {
    const file = e.target.files?.[0];
    if (file) await runImport(await file.text(), file.name);
    e.target.value = "";
  };

  const onDrop: React.DragEventHandler<HTMLDivElement> = async (e) => {
    e.preventDefault();
    setDropActive(false);
    const file = e.dataTransfer.files?.[0];
    if (file) await runImport(await file.text(), file.name);
  };

  if (!opsOk) {
    return (
      <Card title="This function needs newer firmware" data-testid="profiles-firmware-gate">
        <p className="field-text">This dongle's firmware doesn't support editing sound profiles from the page yet. Update the firmware to edit them here.</p>
      </Card>
    );
  }

  if (libraryState.phase === "loading" && !snapshot) {
    return <p className="field field-body">Loading sound profiles…</p>;
  }

  if (libraryState.phase === "error" && !snapshot) {
    return (
      <Alert
        tone="error"
        title="Couldn't load the sound profiles from the dongle."
        actions={
          <Button variant="outline" onClick={() => void library.refreshLibrary()}>
            Retry
          </Button>
        }
      />
    );
  }

  const problem = error ? (
    <div ref={errorRef}>
      <Alert
        tone="error"
        title={error}
        actions={
          errorKind === "conflict" ? (
            <Button variant="outline" size="sm" onClick={() => void handleReload()} data-testid="reload-button">
              Reload
            </Button>
          ) : null
        }
      />
    </div>
  ) : null;

  const full = selectable.length >= maxEffects;
  const empty = selectable.length === 0 && !draft;

  return (
    <div
      ref={rootRef}
      className="field pl-fx-root"
      onDragOver={(e) => {
        e.preventDefault();
        setDropActive(true);
      }}
      onDragLeave={() => setDropActive(false)}
      onDrop={onDrop}
      onPointerDownCapture={markTouched}
      onKeyDownCapture={markTouched}
      onClickCapture={markTouched}
      onChangeCapture={markTouched}
      onDropCapture={markTouched}
      data-testid="sound-profiles"
    >
      {dropActive ? <div className="field-scrim pl-fx-drop">Drop to import as a sound profile</div> : null}
      <input ref={fileInputRef} type="file" accept=".txt,text/plain" hidden onChange={onFileChosen} data-testid="import-file-input" />

      {empty ? (
        <div className="flex flex-col gap-4">
          {problem}
          <Card className="pl-fx-empty" data-testid="profiles-empty">
            <h2 className="field-section mb-1.5">No sound profiles yet</h2>
            <p className="field-text mx-auto mb-4 max-w-[52ch]">A profile is an equaliser curve plus crossfeed and mic boost. It is stored on the dongle and follows the headphones you give it to.</p>
            <Button type="button" onClick={() => requestOpen("new")}>
              New profile
            </Button>
          </Card>
        </div>
      ) : (
        <div className={compact ? "pl-fx" : "pl-fx pl-fx--split"}>
          {compact && detailOpen ? null : (
            <ProfileList
              profiles={selectable}
              devices={devices}
              max={maxEffects}
              selectedId={isNew ? null : selectedId}
              draftName={isNew && draft ? draft.name : null}
              dirty={dirty}
              onSelect={requestOpen}
              onOpenDraft={() => setDetailOpen(true)}
              onNew={() => requestOpen("new")}
            />
          )}
          {!editorShown ? (
            problem
          ) : (
            <div className="pl-fx-main" data-testid="profile-editor">
              {compact ? (
                <Button type="button" variant="ghost" className="pl-fx-back" onClick={() => setDetailOpen(false)} data-testid="profile-back">
                  ‹ All profiles
                </Button>
              ) : null}
              {draft && nameCheck ? (
                <>
                  <ProfileEditor
                    draft={draft}
                    nameCheck={nameCheck}
                    nameRef={nameRef}
                    selectedBand={selectedBand}
                    savedId={isNew ? null : selectedId}
                    profiles={selectable}
                    devices={devices}
                    connectedName={connectedDevice?.name ?? null}
                    live={live}
                    bypass={bypass}
                    micBoost={micBoostOk}
                    onLive={(on) => {
                      setLive(on);
                      if (!on) setBypass(false);
                    }}
                    onBypass={() => setBypass((b) => !b)}
                    onPatch={patchDraft}
                    onSelectBand={setSelectedBand}
                    onPatchBand={patchBand}
                    onAddBand={addBand}
                    onRemoveBand={removeBand}
                    onAssign={(addr, on) => void handleAssign(addr, on ? selectedId! : 0)}
                  />
                  {problem}
                  <div className="pl-fx-status" role="status" data-testid="profile-status">
                    {saveMsg ? <p>{saveMsg}</p> : null}
                    {dirty ? <p>Saving writes flash; audio may hiccup for a moment.</p> : null}
                    {!draft.eqLocked ? <p>Made on the device. Saving here stores exact values, so its band rows become read-only on the device.</p> : null}
                  </div>
                  <div className="flex flex-wrap justify-between gap-2">
                    <div className="flex flex-wrap gap-2">
                      <Button type="button" disabled={!canSave || saving} onClick={() => void handleSave()} data-testid="save-button">
                        {saving ? "Saving…" : dirty ? "Save to dongle" : "Saved"}
                      </Button>
                      <Button type="button" variant="outline" disabled={!dirty} onClick={handleRevert}>
                        Revert
                      </Button>
                    </div>
                    <div className="flex flex-wrap gap-2">
                      <Button type="button" variant="outline" disabled={full} onClick={handleDuplicate}>
                        Duplicate
                      </Button>
                      <Button type="button" variant="outline" className="pl-btn--danger" disabled={isNew} onClick={handleDeleteClick}>
                        Delete…
                      </Button>
                    </div>
                  </div>
                </>
              ) : (
                problem
              )}
            </div>
          )}
        </div>
      )}

      {modal ? (
        <ProfileDialogs
          modal={modal}
          name={draft?.name ?? ""}
          micBoost={micBoostOk}
          onClose={() => setModal(null)}
          onDiscard={(target) => {
            setModal(null);
            closeDraft();
            openTarget(target);
          }}
          onSaveFirst={async (target) => {
            setModal(null);
            // A refused save keeps the draft: nothing to switch away from.
            if (await handleSave()) openTarget(target);
          }}
          onDelete={() => {
            setModal(null);
            void doDelete();
          }}
          onImportCopy={(copyName, blob) => {
            setModal(null);
            if (effects.length >= maxEffects) fail(fullMessage);
            else void commitImportedBlob(blob, copyName, null);
          }}
          onImportReplace={(collidesWithId, blob) => {
            setModal(null);
            void commitImportedBlob(blob, null, collidesWithId);
          }}
          onFlat={() => {
            setModal(null);
            openTarget("flat");
          }}
          onChooseFile={() => {
            setModal(null);
            fileInputRef.current?.click();
          }}
          onPasted={(text) => {
            setModal(null);
            void runImport(text, "Pasted");
          }}
        />
      ) : null}
    </div>
  );
}
