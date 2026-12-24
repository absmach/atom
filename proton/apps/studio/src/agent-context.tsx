import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { useProject } from "./project";
import { ask } from "./server";
import { keepView, loadView } from "./view";

export type Terminals = {
  agents: { kind: string; label: string; installed: boolean }[];
  open: { id: number; kind: string; working: boolean }[];
};

/** What an agent is asked for. The server finds the words. */
export type Task =
  | { task: "said"; text: string }
  | { task: "seed" | "squash" | "drift" | "indexes" | "put_back" }
  | { task: "build_ui" | "fix_ui" | "name_theme" | "set_fonts" | "new_app" }
  | { task: "more_rows"; model: string }
  | { task: "about_table"; table: string; question: number }
  | { task: "review"; what: string }
  | { task: "fix_check"; id: string }
  | { task: "notes"; ids: number[] };

/** What is done before an agent is asked: it reads the project's files, so
 * what a page has yet to write there comes first. */
export const beforeAgents = new Set<() => Promise<unknown>>();

export function useTerminals() {
  // Another program's page has none: see `Embedded`.
  const { data: project } = useProject();
  return useQuery({
    enabled: project?.embedded === false,
    queryKey: ["terminals"],
    queryFn: ({ signal }) => ask<Terminals>("/terminals", { signal }),
  });
}

function useAgentsState() {
  const client = useQueryClient();
  const { data } = useTerminals();
  /** Whether their pane is shown. */
  const [pane, setPane] = React.useState(false);
  const [shown, setShown] = React.useState<number | null>(null);
  const { data: left } = useQuery({
    queryKey: ["view"],
    queryFn: loadView,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const [kind, setKind] = React.useState<string | null>(null);

  const installed = data?.agents.filter((a) => a.installed) ?? [];
  const picked = installed.find((a) => a.kind === (kind ?? left?.agent));
  const chosen = picked ?? installed[0];
  const current = data?.open.find((t) => t.id === shown) ?? data?.open.at(-1);

  const open = data?.open ?? [];
  return {
    /** What the agents do: one that waits may want an answer. */
    agents: open.some((t) => t.working)
      ? ("working" as const)
      : open.length
        ? ("waiting" as const)
        : ("none" as const),
    pane,
    setPane,
    terminals: data,
    installed,
    chosen,
    /** Whether someone chose it, for this project; nothing until known. */
    picked: data && left ? !!picked : undefined,
    choose(kind: string) {
      keepView({ agent: kind });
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
        await Promise.all([...beforeAgents].map((first) => first()));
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
