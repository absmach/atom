import { useQuery } from "@tanstack/react-query";
import { ask } from "../server";
import { useView, Views } from "../views";
import type { Asked, Part } from "../wizard";
import { useWork } from "../work";
import { Canvas } from "./canvas";
import { Check } from "./check";
import { Look } from "./look";
import { Screens } from "./screens";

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

export type Choices = {
  roles: string[];
  fields: [string, string[]][];
  required: string[];
  actions: [string, string[]][];
  parts: string[];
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
  technology: string;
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
  choices: Record<string, Choices>;
  settings: Settings & { dev: string };
  settings_error: string | null;
  offers: {
    styles: [string, string][];
    technologies: [string, string][];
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

export type Change =
  | { do: "suggest" | "fix_all" }
  | { do: "add" | "remove"; id: string }
  | { do: "person"; role: string }
  | { do: "title"; id: string; title: string }
  | { do: "role"; id: string; role: string }
  | { do: "field"; id: string; field: string }
  | { do: "action"; id: string; action: string; role: string }
  | { do: "part"; id: string; model: string }
  | { do: "fix"; id: string; message: string };

/** Changes the planned screens, in their file. */
export function useScreens() {
  return useWork((change: Change) => ask("/ui/screens", { body: change }));
}

export const problems = (ui: Ui) =>
  ui.found.filter((f) => f.level === "problem");

const VIEWS = {
  look: { label: "Look", View: Look },
  screens: { label: "Screens", View: Screens },
  check: { label: "Check", View: Check },
  canvas: { label: "Canvas", View: Canvas },
};

/** The app's own UI: what it needs, how it looks, and having it built. */
export function UiTab() {
  const { View } = useView(VIEWS);
  const { data, error } = useQuery({
    queryKey: ["ui"],
    queryFn: ({ signal }) => ask<Ui>("/ui", { signal }),
  });
  return (
    <div className="flex h-full flex-col">
      <div className="border-b bg-card px-3 py-1.5">
        <Views label="The app's UI" path="/ui" views={VIEWS} />
      </div>
      <div
        className={`min-h-0 grow ${View === Canvas ? "flex flex-col" : "overflow-y-auto"}`}
      >
        {error ? (
          <p role="alert" className="p-6 text-sm text-destructive">
            {error.message}
          </p>
        ) : data ? (
          <View ui={data} />
        ) : (
          <p className="p-6 text-sm text-muted-foreground">
            Checking the access rules…
          </p>
        )}
      </div>
    </div>
  );
}
