import type { IconName } from "../components/Icon";

export type PageId = "home" | "headphones" | "sound" | "dongle";

/** A full-column task that replaces the page. `firstRun` also hides the navigation. */
export type FlowId = "pairing" | "firstRun";

export interface Route {
  page: PageId;
  flow: FlowId | null;
}

export const PAGES: readonly { id: PageId; label: string; icon: IconName }[] = [
  { id: "home", label: "Home", icon: "home" },
  { id: "headphones", label: "Headphones", icon: "headphones" },
  { id: "sound", label: "Sound", icon: "sound" },
  { id: "dongle", label: "Dongle", icon: "dongle" },
];

export const isPageId = (v: string | null): v is PageId => PAGES.some((p) => p.id === v);
