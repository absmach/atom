import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { useProject } from "./project";
import { ask } from "./server";
import type { Left } from "./tasks";
import type { Turns } from "./turns";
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

function useTurns() {
  const { data: project } = useProject();
  return useQuery({
    enabled: project?.embedded === false,
    queryKey: ["turns"],
    queryFn: ({ signal }) => ask<Turns>("/turns", { signal }),
  });
}

function useLeft() {
  const { data: project } = useProject();
  return useQuery({
    enabled: project?.embedded === false,
    queryKey: ["tasks"],
    queryFn: ({ signal }) => ask<Left[]>("/tasks", { signal }),
  });
}

/** The names of the agents that run outside Studio, with Proton's tools. */
export function useOutside() {
  const { data: project } = useProject();
  return useQuery({
    enabled: project?.embedded === false,
    queryKey: ["outside"],
    queryFn: ({ signal }) => ask<string[]>("/outside", { signal }),
    // One that is killed says nothing of it.
    refetchInterval: (query) => (query.state.data?.length ? 10_000 : false),
  });
}

/** The turn whose conversation the next one goes on with, if it can. */
export function goesOn(turns: Turns | undefined, kind: string) {
  const last = turns?.turns.at(-1)?.turn;
  const can =
    last?.agent === kind && last.conversation && last.status !== "undone";
  return can ? last.id : null;
}

/** Whether the last turn has ended, no person has to agree to it, and the next
 * may begin by itself. */
export function goneWell(turns: Turns | undefined) {
  const status = turns?.turns.at(-1)?.turn.status;
  if (!turns || turns.working || turns.waiting) return false;
  return (
    typeof status === "object" &&
    ["done", "failing", "waiting"].includes(status.ended)
  );
}

function useAgentsState() {
  const client = useQueryClient();
  const { data } = useTerminals();
  const { data: turns } = useTurns();
  const { data: tasks } = useLeft();
  /** The next request begins a conversation of its own. */
  const [afresh, setAfresh] = React.useState(false);
  /** What was typed while an agent worked, the oldest first. */
  const [queued, setQueued] = React.useState<string[]>([]);
  const one = React.useRef(false);
  const [sending, setSending] = React.useState(false);
  /** Whether their pane is shown. */
  const [pane, setPane] = React.useState(false);
  const [shown, setShown] = React.useState<number | null>(null);
  const { data: left } = useQuery({
    queryKey: ["view"],
    queryFn: loadView,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const [kind, setKind] = React.useState<string | null>(null);
  const [leaves, setLeaves] = React.useState<boolean | null>(null);

  const installed = data?.agents.filter((a) => a.installed) ?? [];
  const picked = installed.find((a) => a.kind === (kind ?? left?.agent));
  const chosen = picked ?? installed[0];
  // With none that Studio can run, only the person's own is left.
  const own = !!data && (!chosen || (leaves ?? left?.own ?? false));
  const current = data?.open.find((t) => t.id === shown);

  /** Leave it for the person's own agent, or ask the one in the terminal
   * that is shown, or for a turn. Whether it was asked. */
  const hand = async (task: Task) => {
    try {
      await Promise.all([...beforeAgents].map((first) => first()));
      if (own) {
        await ask("/tasks", { body: task });
        await client.invalidateQueries({ queryKey: ["tasks"] });
        setShown(null);
        return true;
      }
      if (!chosen) throw new Error("No agent is installed");
      if (current) {
        const { id } = await ask<{ id: number }>("/terminals/ask", {
          body: {
            ...task,
            id: current.id,
            kind: chosen.kind,
            size: [100, 30],
          },
        });
        await client.invalidateQueries({ queryKey: ["terminals"] });
        setShown(id);
        return true;
      }
      // A new app begins with its plan alone.
      const alone = afresh || task.task === "new_app";
      const after = alone ? null : goesOn(turns, chosen.kind);
      await ask("/turns", { body: { ...task, kind: chosen.kind, after } });
      await client.invalidateQueries({ queryKey: ["turns"] });
      setAfresh(false);
      return true;
    } catch (e) {
      toast.error((e as Error).message);
      return false;
    }
  };

  /** Ask for all that waits, and `more`, as one request. Whether it was. */
  const sendQueued = async (more = "") => {
    if (one.current) return false;
    one.current = true;
    setSending(true);
    const text = [...queued, more.trim()].filter(Boolean).join("\n\n");
    const asked = await hand({ task: "said", text });
    if (asked) setQueued((now) => now.slice(queued.length));
    one.current = false;
    setSending(false);
    return asked;
  };
  // What was typed while the agent worked goes to it once it is done. After
  // one that was stopped, failed or was undone, a person sends it.
  const next = !own && !current && queued.length > 0 && goneWell(turns);
  // biome-ignore lint/correctness/useExhaustiveDependencies: once for each end
  React.useEffect(() => {
    if (next) sendQueued();
  }, [next]);

  const open = data?.open ?? [];
  return {
    /** What the agents do: one that waits may want an answer. */
    agents:
      turns?.working || open.some((t) => t.working)
        ? ("working" as const)
        : open.length ||
            turns?.waiting ||
            tasks?.some((t) => t.state !== "done")
          ? ("waiting" as const)
          : ("none" as const),
    pane,
    setPane,
    terminals: data,
    turns,
    /** What was left for an agent in the person's own terminal. */
    tasks,
    /** Whether requests are left there, and not run by Studio. */
    own,
    setOwn(own: boolean) {
      keepView({ own });
      setLeaves(own);
    },
    afresh,
    setAfresh,
    installed,
    chosen,
    /** Whether someone chose it, for this project; nothing until known. */
    picked: data && left ? !!picked : undefined,
    choose(kind: string) {
      keepView({ agent: kind });
      setKind(kind);
    },
    /** The terminal that is shown; none, the turns are. */
    current,
    show: setShown,
    /** Hand it to an agent, and show what comes of it. */
    request(task: Task) {
      setPane(true);
      return hand(task);
    },
    queued,
    setQueued,
    sendQueued,
    /** Whether a request is on its way, and its turn yet to begin. */
    sending,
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
