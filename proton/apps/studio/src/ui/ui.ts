import type { Asked, Part } from "../wizard";

export type Screen = {
  id: string;
  title: string;
  kind: "list" | "detail" | "create" | "edit";
  model: string;
  roles: string[];
  fields: string[];
  only: Record<string, string[]>;
  actions: Record<string, string[]>;
  preset: Record<string, string>;
  parts: string[];
};

export type Found = {
  level: "problem" | "note";
  screen: string | null;
  message: string;
  /** What its button says, when one change takes it away. */
  fix: string | null;
};

export type Visit = {
  screen: string;
  role: string;
  person: string;
  path: string;
  problems: string[];
  notes: string[];
  picture: string | null;
};

export type Palette = {
  label: string;
  colors: { primary: string; accent: string; background: string; text: string };
};

/** What a person chooses of the look. */
export type Settings = {
  style: string;
  color: string;
  accent: string;
  background: string;
  text: string;
  font: string;
  layout: string;
  device: string;
  notes: string;
};

export type Ui = {
  error: string | null;
  plan: Screen[] | null;
  suggested: Screen[];
  people: string[];
  found: Found[];
  settings: Settings & { dev: string };
  settings_error: string | null;
  offers: {
    styles: [string, string][];
    devices: string[];
    palettes: Palette[];
    fonts: { label: string; heading: string; body: string; stack: string }[];
    layouts: [string, string][];
  };
  /** What an agent suggests for this app, and whether it makes the UI. */
  ideas: {
    questions: Asked[];
    palettes: Palette[];
    asked: boolean;
    making: boolean;
    /** It was made: every screen opened as it should. */
    made: boolean;
  };
  /** The roles that may not see their own tenant. */
  blind: string[];
  report: Visit[];
  /** How each planned screen stands, and the sign-in page. */
  made: Part[];
  sign_in: string;
  checking: string | null;
  skipped: boolean;
};

export const problems = (ui: Ui) =>
  ui.found.filter((f) => f.level === "problem");

/** Whether there is a UI, and no agent making it: it is changed on the canvas
 * from then on, and Look is only for having it made anew. */
export const built = (ui: Ui) => !!ui.settings.dev.trim() && !ui.ideas.making;
