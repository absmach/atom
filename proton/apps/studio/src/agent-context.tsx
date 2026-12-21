import type { Turn } from "@atom/agent";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { ask } from "./server";

export type Terminals = {
  agents: { kind: string; label: string; installed: boolean }[];
  open: { id: number; kind: string }[];
};

/** What an agent is asked for. The server finds the words. */
export type Task =
  | { task: "said"; text: string }
  | { task: "seed" | "squash" | "drift" | "indexes" }
  | { task: "build_ui" | "fix_ui" | "new_app" }
  | { task: "from_spec"; files: string[]; notes: string[] }
  | { task: "more_rows"; model: string }
  | { task: "about_table"; table: string; question: number }
  | { task: "review"; what: string }
  | { task: "fix_check"; id: string }
  | { task: "notes"; ids: number[] };

export function useTerminals() {
  return useQuery({
    queryKey: ["terminals"],
    queryFn: ({ signal }) => ask<Terminals>("/terminals", { signal }),
  });
}

type Work = {
  agents: { kind: string; can: { cost: boolean; held_by: string } }[];
  /** The newest first. */
  turns: Turn[];
  busy: boolean;
};

const KIND = "proton-agent";
const MODEL = "proton-agent-model";
const WAY = "proton-agent-way";
/** What is asked for as the person reads it, where it is not their own words. */
const ASKED: Record<Exclude<Task["task"], "said">, string> = {
  seed: "Write sample data",
  squash: "Squash the migrations",
  drift: "Bring the migrations in line with the model",
  indexes: "Add indexes for the queries that read a whole table",
  build_ui: "Build the app's UI",
  fix_ui: "Fix what the browser found",
  new_app: "Build a new app from my answers",
  from_spec: "Build a new app from my documents",
  more_rows: "Add rows like these",
  about_table: "Look at a table",
  review: "Review a migration",
  fix_check: "Fix a check that fails",
  notes: "Do what my notes on the screens say",
};

function useAgentsState() {
  const client = useQueryClient();
  const { data } = useTerminals();
  /** Whether their pane is shown. */
  const [pane, setPane] = React.useState(false);
  const [shown, setShown] = React.useState<number | null>(null);
  /** A conversation whose turns are checked, or the agent's own terminal. */
  const [way, setWay] = React.useState<"chat" | "terminal">(() =>
    localStorage.getItem(WAY) === "terminal" ? "terminal" : "chat",
  );
  const { data: work } = useQuery({
    queryKey: ["agent"],
    queryFn: ({ signal }) => ask<Work>("/agent", { signal }),
  });
  /** After which turn a new conversation begins. */
  const [since, setSince] = React.useState(0);
  const last = work?.turns.find((t) => t.id > since && t.status !== "undone");
  const [models, setModels] = React.useState<Record<string, string>>(() =>
    JSON.parse(localStorage.getItem(MODEL) ?? "{}"),
  );
  const [kind, setKind] = React.useState(() => localStorage.getItem(KIND));

  const installed = data?.agents.filter((a) => a.installed) ?? [];
  const chosen = installed.find((a) => a.kind === kind) ?? installed[0];
  const current = data?.open.find((t) => t.id === shown) ?? data?.open.at(-1);

  const model = models[chosen?.kind ?? ""] ?? "";

  return {
    pane,
    setPane,
    terminals: data,
    installed,
    chosen,
    choose(kind: string) {
      localStorage.setItem(KIND, kind);
      setKind(kind);
    },
    current,
    show: setShown,
    way,
    setWay(way: "chat" | "terminal") {
      localStorage.setItem(WAY, way);
      setWay(way);
    },
    work,
    /** The last turn of the conversation that goes on. */
    last,
    begin: () => setSince(work?.turns[0]?.id ?? 0),
    model,
    setModel(model: string) {
      const all = { ...models, [chosen?.kind ?? ""]: model };
      localStorage.setItem(MODEL, JSON.stringify(all));
      setModels(all);
    },
    /** Ask the agent that is shown, or start one. Whether it was asked. */
    async request(task: Task, asked?: string) {
      setPane(true);
      if (!chosen) {
        toast.error("No agent is installed");
        return false;
      }
      try {
        if (way === "chat") {
          const said = task.task === "said" ? task.text : ASKED[task.task];
          await ask("/agent", {
            body: {
              ...task,
              asked: asked ?? said,
              agent: last?.agent ?? chosen.kind,
              model: last ? last.model : model,
              after: last?.id ?? null,
            },
          });
          await client.invalidateQueries({ queryKey: ["agent"] });
          return true;
        }
        const { id } = await ask<{ id: number }>("/terminals/ask", {
          body: {
            ...task,
            id: current?.id ?? null,
            kind: chosen.kind,
            size: [100, 30],
          },
        });
        await client.invalidateQueries({ queryKey: ["terminals"] });
        setShown(id);
        return true;
      } catch (e) {
        toast.error((e as Error).message);
        return false;
      }
    },
  };
}

const Agents = React.createContext<ReturnType<typeof useAgentsState> | null>(
  null,
);

export function AgentsProvider({ children }: { children: React.ReactNode }) {
  return <Agents value={useAgentsState()}>{children}</Agents>;
}

export function useAgents() {
  const agents = React.useContext(Agents);
  if (!agents) throw new Error("no AgentsProvider");
  return agents;
}
