import { Button } from "@atom/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { Textarea } from "@atom/ui/textarea";
import { ArrowUp, MessageSquarePlus, Square } from "lucide-react";
import * as React from "react";
import { useAgents, useOutside } from "./agent-context";
import { ask } from "./server";
import { LeftTasks, Outside } from "./tasks";
import { OneTurn } from "./turns";
import { useWork } from "./work";

/** Of the choice of an agent: the one the person runs themselves. */
const OWN = "own";

/** The turns of the agent, and where it is asked for the next. */
export function Work() {
  const { turns, tasks, own } = useAgents();
  const { data: outside } = useOutside();
  const end = React.useRef<HTMLDivElement>(null);
  const size = turns?.turns.reduce((n, t) => n + t.events.length, 0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: what came is new
  React.useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [size, turns?.working, tasks?.length]);
  if (!turns) return null;
  const last = turns.turns.at(-1)?.turn.id;
  return (
    <div className="flex min-h-0 grow flex-col">
      <div className="grid min-h-0 grow auto-rows-min gap-6 overflow-y-auto p-4">
        {turns.turns.length || tasks?.length ? null : (
          <p className="text-sm text-muted-foreground">
            {own
              ? "Ask for a change. It waits here until the agent in your own terminal takes it."
              : "Ask for a change. The agent works on the project's files, Studio checks what it did, and you can undo it."}
          </p>
        )}
        {turns.turns.map((t) => (
          <OneTurn
            key={t.turn.id}
            turn={t}
            last={t.turn.id === last}
            waits={t.turn.id === turns.waiting}
          />
        ))}
        <LeftTasks tasks={tasks ?? []} connected={!!outside?.length} />
        <div ref={end} />
      </div>
      {own && outside ? (
        <div className="px-4 pb-2">
          <Outside names={outside} />
        </div>
      ) : null}
      <Composer />
    </div>
  );
}

/** Who is asked, and whether it goes on with what was said before. */
export function Asked() {
  const { own, setOwn, chosen, installed, choose, afresh, setAfresh } =
    useAgents();
  return (
    <div className="flex shrink-0 items-center gap-1">
      <Select
        value={own ? OWN : chosen?.kind}
        onValueChange={(to) => {
          setOwn(to === OWN);
          if (to !== OWN) choose(to);
        }}
      >
        <SelectTrigger aria-label="Agent" size="sm">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {installed.map((a) => (
            <SelectItem key={a.kind} value={a.kind}>
              {a.label}
            </SelectItem>
          ))}
          <SelectItem value={OWN}>My own terminal</SelectItem>
        </SelectContent>
      </Select>
      {own ? null : (
        <Button
          size="sm"
          variant="ghost"
          aria-label="New conversation"
          aria-pressed={afresh}
          className="aria-pressed:bg-tint aria-pressed:text-link"
          title="New conversation: the agent forgets what was said before"
          onClick={() => setAfresh(!afresh)}
        >
          <MessageSquarePlus />
          <span className="@max-md:hidden">New conversation</span>
        </Button>
      )}
    </div>
  );
}

/** Where the agent is asked. What is typed stays until it is sent. */
function Composer() {
  const { turns, own, request } = useAgents();
  const [text, setText] = React.useState("");
  const [asking, setAsking] = React.useState(false);
  const stop = useWork(
    () => ask("/turns", { method: "DELETE" }),
    () => "Stopping",
  );
  const { working, waiting } = turns ?? {};
  // What is left for later waits for nothing.
  const can = !!text.trim() && !asking && (own || (!working && !waiting));
  const send = async () => {
    if (!can) return;
    setAsking(true);
    if (await request({ task: "said", text })) setText("");
    setAsking(false);
  };
  return (
    <form
      className="relative shrink-0 border-t p-3"
      onSubmit={(e) => {
        e.preventDefault();
        send();
      }}
    >
      <Textarea
        aria-label="Ask the agent"
        className="max-h-60 resize-none pr-12"
        placeholder={
          waiting && !own
            ? "Accept or undo its work first"
            : "Ask for a change…"
        }
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing)
            return;
          e.preventDefault();
          send();
        }}
      />
      {working && !own ? (
        <Button
          size="icon"
          className="absolute right-5 bottom-5 rounded-full"
          aria-label="Stop the agent"
          title="Stop the agent"
          disabled={stop.isPending}
          onClick={() => stop.mutate(undefined)}
        >
          <Square className="size-3 fill-current" />
        </Button>
      ) : (
        <Button
          type="submit"
          size="icon"
          className="absolute right-5 bottom-5 rounded-full"
          aria-label="Send"
          disabled={!can}
        >
          <ArrowUp />
        </Button>
      )}
    </form>
  );
}
