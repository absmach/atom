// How Studio was left on this project, kept by the server with the project:
// each run of Studio is at another address, whose page keeps nothing.

import type { PaneKeeper, PaneView } from "@atom/ui/pane";
import { ask } from "./server";

export type View = {
  /** The page: its path and query. */
  path?: string;
  /** The agent chosen for the project. */
  agent?: string;
  /** Whether requests are left for an agent in the person's own terminal. */
  own?: boolean;
  /** The role the canvas shows, unless it shows one person. */
  role?: string;
  /** Who the app is seen as. */
  person?: string;
  /** Whether the canvas shows the panel of the picked element. */
  element?: boolean;
  /** Whether Design shows the files, and what it says of all models. */
  source?: boolean;
  overview?: boolean;
  /** How the panes were left, by name. */
  panes?: Record<string, PaneView>;
};

let now: View = {};
let loading: Promise<View> | null = null;
let timer = 0;

/** The view as it was left, asked once. */
export function loadView(): Promise<View> {
  loading ??= ask<View>("/studio/view")
    .catch(() => ({}))
    .then((v) => {
      now = { ...v, ...now };
      return now;
    });
  return loading;
}

/** The view as known now, without asking. */
export const view = () => now;

/** Keep a change of the view, written a moment after the last. */
export function keepView(change: Partial<View>) {
  now = { ...now, ...change };
  clearTimeout(timer);
  timer = window.setTimeout(() => {
    ask("/studio/view", { method: "PUT", body: now }).catch(() => {});
  }, 600);
}

/** Keeps the panes with the rest of the view. */
export const PANES: PaneKeeper = {
  load: (name) => now.panes?.[name] ?? {},
  keep: (name, pane) => keepView({ panes: { ...now.panes, [name]: pane } }),
};
