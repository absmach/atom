import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { Textarea } from "@atom/ui/textarea";
import { ArrowUp, MessageSquarePlus, Square, X } from "lucide-react";
import * as React from "react";
import { goesOn, useAgents, useOutside } from "./agent-context";
import { ask } from "./server";
import { LeftTasks, Outside } from "./tasks";
import { OneTurn, type Turn } from "./turns";
import { useWork } from "./work";

/** Of the choice of an agent: the one the person runs themselves. */
const OWN = "own";

/** The turns of the agent, and where it is asked for the next. */
export function Work() {
  const { turns, tasks, own, afresh } = useAgents();
  const { data: outside } = useOutside();
  const end = React.useRef<HTMLDivElement>(null);
  const size = turns?.turns.reduce((n, t) => n + t.events.length, 0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: what came is new
  React.useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [size, turns?.working, tasks?.length, afresh]);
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
        {turns.turns.map((t, i) => (
          <React.Fragment key={t.turn.id}>
            {forgets(turns.turns[i - 1], t) ? <Forgets /> : null}
            <OneTurn
              turn={t}
              last={t.turn.id === last}
              waits={t.turn.id === turns.waiting}
            />
          </React.Fragment>
        ))}
        {afresh && !own ? <Forgets /> : null}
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

/** Whether `next` was asked without what was said in the turn `before`. */
const forgets = (before: Turn | undefined, next: Turn) =>
  !!before?.turn.conversation &&
  !!next.turn.conversation &&
  before.turn.conversation !== next.turn.conversation;

const Forgets = () => (
  <p className="flex animate-arrive items-center gap-3 text-xs text-muted-foreground before:h-px before:grow before:bg-border after:h-px after:grow after:bg-border">
    New conversation: the agent forgets what is above
  </p>
);

/** Who is asked, and whether it goes on with what was said before. */
export function Asked() {
  const { turns, own, setOwn, chosen, installed, choose, afresh, setAfresh } =
    useAgents();
  // Nothing was said that it could forget.
  const fresh = !chosen || goesOn(turns, chosen.kind) === null;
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
      {own || fresh ? null : (
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="New conversation"
          aria-pressed={afresh}
          className="aria-pressed:bg-tint aria-pressed:text-link"
          title="New conversation: the agent forgets what was said before"
          onClick={() => setAfresh(!afresh)}
        >
          <MessageSquarePlus />
        </Button>
      )}
    </div>
  );
}

/** Where the agent is asked. What is typed stays until it is sent; what is
 * sent while the agent works waits here until it is done. */
function Composer() {
  const { turns, own, afresh, queued, setQueued, sendQueued, sending } =
    useAgents();
  const [text, setText] = React.useState("");
  const box = React.useRef<HTMLTextAreaElement>(null);
  React.useEffect(() => {
    if (afresh) box.current?.focus();
  }, [afresh]);
  const stop = useWork(() => ask("/turns", { method: "DELETE" }));
  // What is left for the person's own agent waits for nothing.
  const working = !own && (sending || turns?.working);
  const waiting = !own && turns?.waiting;
  const typed = !!text.trim();
  const can = !waiting && (typed || (!working && !!queued.length));
  const send = async () => {
    if (!can) return;
    setText("");
    if (working) setQueued((all) => [...all, text.trim()]);
    else if (!(await sendQueued(text))) back(text);
  };
  /** Into the box again, before what is typed there since. */
  const back = (said: string) =>
    setText((t) => (t.trim() ? `${said}\n\n${t}` : said));
  const says = waiting
    ? "Accept or undo its work first"
    : working
      ? "Ask for more, for when it is done…"
      : queued.length
        ? "Send what waits, or add to it…"
        : afresh && !own
          ? "Ask for a change, in a new conversation…"
          : "Ask for a change…";
  return (
    <form
      className="relative shrink-0 border-t p-3"
      onSubmit={(e) => {
        e.preventDefault();
        send();
      }}
    >
      {queued.length ? (
        <ol
          aria-label="Waits to be sent"
          className="mb-2 grid max-h-40 gap-1 overflow-y-auto text-sm text-muted-foreground"
        >
          {queued.map((q, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: they have no name
            <li key={i} className="flex items-start gap-1">
              <p className="grow rounded-lg bg-muted px-2.5 py-1 whitespace-pre-wrap">
                {q}
              </p>
              <Button
                size="icon-xs"
                variant="ghost"
                aria-label={`Take back: ${q}`}
                title="Take it back into the box"
                onClick={() => {
                  setQueued((all) => all.filter((_, at) => at !== i));
                  back(q);
                }}
              >
                <X />
              </Button>
            </li>
          ))}
        </ol>
      ) : null}
      <Textarea
        ref={box}
        aria-label="Ask the agent"
        className={cn(
          "max-h-60 resize-none pr-12",
          working && typed && "pr-21",
        )}
        placeholder={says}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing)
            return;
          e.preventDefault();
          send();
        }}
      />
      <div className="absolute right-5 bottom-5 flex gap-1">
        {working && !typed ? null : (
          <Button
            type="submit"
            size="icon"
            variant={working ? "outline" : "default"}
            className="rounded-full"
            aria-label={working ? "Send when it is done" : "Send"}
            title={working ? "Send when it is done" : "Send"}
            disabled={!can}
          >
            <ArrowUp />
          </Button>
        )}
        {working ? (
          <Button
            size="icon"
            className="rounded-full"
            aria-label="Stop the agent"
            title="Stop the agent"
            disabled={stop.isPending}
            onClick={() => stop.mutate(undefined)}
          >
            <Square className="size-3 fill-current" />
          </Button>
        ) : null}
      </div>
    </form>
  );
}
