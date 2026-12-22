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

const KIND = "proton-agent";

function useAgentsState() {
  const client = useQueryClient();
  const { data } = useTerminals();
  /** Whether their pane is shown. */
  const [pane, setPane] = React.useState(false);
  const [shown, setShown] = React.useState<number | null>(null);
  const [kind, setKind] = React.useState(() => localStorage.getItem(KIND));

  const installed = data?.agents.filter((a) => a.installed) ?? [];
  const chosen = installed.find((a) => a.kind === kind) ?? installed[0];
  const current = data?.open.find((t) => t.id === shown) ?? data?.open.at(-1);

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
    /** Ask the agent that is shown, or start one. Whether it was asked. */
    async request(task: Task) {
      setPane(true);
      if (!chosen) {
        toast.error("No agent is installed");
        return false;
      }
      try {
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
