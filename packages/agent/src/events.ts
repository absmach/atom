/** What an agent does in a turn, the same for every agent. */
export type AgentEvent =
  | { event: "started"; turn: number; agent: string }
  | { event: "conversation"; id: string }
  | { event: "text"; text: string }
  | { event: "tool"; id: string; name: string; about: string }
  | { event: "tool_end"; id: string; ok: boolean; output: string }
  | { event: "question"; text: string }
  | { event: "usage"; input: number; output: number; cost: number | null }
  | { event: "failure"; message: string }
  | { event: "file"; path: string; change: "added" | "changed" | "removed" }
  | { event: "checking" }
  | {
      event: "checked";
      problems: string[];
      before: number;
      held: string[];
    }
  | { event: "repair"; round: number }
  | { event: "end"; outcome: Outcome };

export type Outcome =
  | "done"
  | "failing"
  | "failed"
  | "out_of_time"
  | "waiting"
  | "stopped";

export type Turn = {
  id: number;
  agent: string;
  model: string | null;
  prompt: string;
  after: number | null;
  status:
    | "running"
    | "undone"
    /** Whoever ran it died at work: what it left is not known for sure. */
    | "interrupted"
    /** Recovered, but not all of it was put back. */
    | "recovered"
    | { ended: Outcome };
  began: number;
  ended: number | null;
  held: string[];
  /** A person agreed to what it held, or to what it left. */
  accepted?: boolean;
};

/** Whether a person has to answer for the turn before another begins:
 * it holds something, however it ended, or it died at work. */
export const waits = (t: Turn) =>
  !t.accepted &&
  (t.held.length > 0 ||
    t.status === "interrupted" ||
    (typeof t.status === "object" && t.status.ended === "waiting"));

/** Who changed a file a turn that was interrupted may have left. */
export type Evidence = "turns" | "changed_since" | "later" | "unknown";

export type Differs = {
  path: string;
  change: "added" | "changed" | "removed";
  evidence: Evidence;
  /** Put back unless a person says otherwise: only what is surely the turn's. */
  restore: boolean;
};

type Of<E extends AgentEvent["event"]> = Extract<AgentEvent, { event: E }>;

export type Step =
  | { kind: "text"; text: string }
  | { kind: "tool"; tool: Of<"tool">; end?: Of<"tool_end"> }
  | { kind: "failure"; text: string }
  | { kind: "checks"; result?: Of<"checked"> }
  | { kind: "repair"; round: number };

/** A turn as it reads: a tool with its result, and the files and what it took
 * by themselves. */
export function read(events: AgentEvent[]) {
  const steps: Step[] = [];
  const files = new Map<string, Of<"file">["change"]>();
  const used = { input: 0, output: 0, cost: null as number | null };
  for (const e of events) {
    switch (e.event) {
      case "text":
      case "question":
        steps.push({ kind: "text", text: e.text });
        break;
      case "tool":
        steps.push({ kind: "tool", tool: e });
        break;
      case "tool_end": {
        const at = steps.findLastIndex(
          (s) => s.kind === "tool" && s.tool.id === e.id && !s.end,
        );
        const step = steps[at];
        if (step?.kind === "tool") steps[at] = { ...step, end: e };
        break;
      }
      case "failure":
        steps.push({ kind: "failure", text: e.message });
        break;
      case "file":
        files.set(e.path, e.change);
        break;
      case "checking":
        steps.push({ kind: "checks" });
        break;
      case "checked":
        if (steps.at(-1)?.kind === "checks") steps.pop();
        steps.push({ kind: "checks", result: e });
        break;
      case "repair":
        steps.push({ kind: "repair", round: e.round });
        break;
      case "usage":
        used.input += e.input;
        used.output += e.output;
        if (e.cost !== null) used.cost = (used.cost ?? 0) + e.cost;
        break;
    }
  }
  return { steps, files: [...files], used };
}

/** The turns of the conversation that `last` ends, the first one first. */
export function conversation(turns: Turn[], last: Turn | undefined) {
  const of: Turn[] = [];
  for (let t = last; t; t = turns.find((o) => o.id === t?.after)) {
    of.unshift(t);
  }
  return of;
}
