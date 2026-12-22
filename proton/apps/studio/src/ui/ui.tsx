import { useQuery } from "@tanstack/react-query";
import { ask } from "../server";
import { useView, Views } from "../views";
import type { Asked, Part } from "../wizard";
import { Canvas } from "./canvas";
import { Look } from "./look";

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

export const problems = (ui: Ui) =>
  ui.found.filter((f) => f.level === "problem");

/** Whether there is a UI, and no agent making it: it is changed on the canvas
 * from then on, and Look is only for having it made anew. */
export const built = (ui: Ui) => !!ui.settings.dev.trim() && !ui.ideas.making;

const look = { label: "Look", View: Look };
const canvas = { label: "Canvas", View: Canvas };
/** The first is the one that the tab opens on. */
const MAKING = { look, canvas };
const BUILT = { canvas, look };

/** The app's own UI: what it needs, how it looks, and having it built. */
export function UiTab() {
  const { data, error } = useQuery({
    queryKey: ["ui"],
    queryFn: ({ signal }) => ask<Ui>("/ui", { signal }),
  });
  const done = !!data && built(data);
  const { View } = useView(done ? BUILT : MAKING);
  return (
    <div className="flex h-full flex-col">
      {data && !done ? (
        <div className="border-b bg-card px-3 py-1.5">
          <Views label="The app's UI" path="/ui" views={MAKING} />
        </div>
      ) : null}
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
