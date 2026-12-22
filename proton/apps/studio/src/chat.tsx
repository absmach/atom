import {
  type AgentEvent,
  waits as asks,
  Composer,
  conversation,
  type Turn,
  TurnView,
} from "@atom/agent";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@atom/ui/alert-dialog";
import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import {
  type QueryClient,
  useMutation,
  useQueries,
  useQueryClient,
} from "@tanstack/react-query";
import { MessageSquarePlus } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { Recover } from "./recover";
import { ask } from "./server";

type Said = { turn: Turn; events: AgentEvent[] };

/** Take in one event, where the page has read those before it. */
export function hear(
  client: QueryClient,
  news: { turn: number; n: number; event: AgentEvent } | null,
) {
  const kind = news?.event.event;
  if (!news || kind === "started" || kind === "end")
    client.invalidateQueries({ queryKey: ["agent"] });
  if (!news) return;
  const key = ["agent-turn", news.turn];
  const now = client.getQueryData<Said>(key);
  if (now?.events.length === news.n)
    client.setQueryData<Said>(key, {
      ...now,
      events: [...now.events, news.event],
    });
  else if (!now || now.events.length < news.n)
    client.invalidateQueries({ queryKey: key });
}

/** The conversation with an agent whose work is checked, and can be undone. */
export function Chat() {
  const client = useQueryClient();
  const { work, terminals, installed, chosen, choose, request, last, begin } =
    useAgents();
  const [forcing, setForcing] = React.useState<[Turn, string] | null>(null);
  const [recovering, setRecovering] = React.useState<Turn | null>(null);
  const turns = work?.turns ?? [];
  const shown = conversation(turns, last);
  const said = useQueries({
    queries: shown.map((t) => ({
      queryKey: ["agent-turn", t.id],
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        ask<Said>(`/agent/${t.id}`, { signal }),
    })),
  });
  const refresh = () => client.invalidateQueries({ queryKey: ["agent"] });
  const undo = useMutation({
    mutationFn: ({ turn, force }: { turn: Turn; force: boolean }) =>
      ask<{ files: number }>(`/agent/${turn.id}/undo`, { body: { force } }),
    onSuccess: ({ files }) => {
      toast.success(`Put back ${files} ${files === 1 ? "file" : "files"}`);
      refresh();
    },
    onError: (e, { turn, force }) =>
      !force && e.message.startsWith("changed since")
        ? setForcing([turn, e.message])
        : toast.error(e.message),
  });
  const accept = useMutation({
    mutationFn: (turn: Turn) =>
      ask(`/agent/${turn.id}/accept`, { method: "POST" }),
    onSuccess: refresh,
    onError: (e) => toast.error(e.message),
  });
  const unrecover = useMutation({
    mutationFn: (turn: Turn) =>
      ask<{ files: number }>(`/agent/${turn.id}/unrecover`, { method: "POST" }),
    onSuccess: refresh,
    onError: (e) => toast.error(e.message),
  });

  // Follow what is said, unless the person reads further up.
  const pane = React.useRef<HTMLDivElement>(null);
  const low = React.useRef(true);
  const length = said.reduce((n, s) => n + (s.data?.events.length ?? 0), 0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: when there is more
  React.useEffect(() => {
    if (low.current) pane.current?.scrollTo(0, pane.current.scrollHeight);
  }, [length, last?.id]);

  const label = (kind: string) =>
    terminals?.agents.find((a) => a.kind === kind)?.label ?? kind;
  const undoable = turns.find((t) => t.status !== "undone");
  const running = last?.status === "running" && !!work?.busy;
  const waits = undoable && asks(undoable);
  const can = work?.agents.find((a) => a.kind === chosen?.kind)?.can;
  return (
    <div className="flex min-h-0 grow flex-col">
      <div
        ref={pane}
        className="grid min-h-0 grow content-start gap-6 overflow-y-auto p-4 [&>*]:min-w-0"
        onScroll={(e) => {
          const p = e.currentTarget;
          low.current = p.scrollHeight - p.scrollTop - p.clientHeight < 40;
        }}
      >
        {shown.length === 0 ? (
          <div className="grid gap-2 text-sm text-muted-foreground">
            <h2 className="font-semibold text-foreground">Ask an agent</h2>
            <p>
              After each turn Proton checks the model, the access rules, the
              tests and the migrations. What newly fails goes back to the agent,
              three times at most. Access that got wider waits for you, and each
              turn can be undone. Rows in the database are not.
            </p>
            {can ? (
              <p>
                What holds {chosen?.label} back: {can.held_by}.
              </p>
            ) : null}
          </div>
        ) : null}
        {shown.map((turn, i) => (
          <TurnView
            key={turn.id}
            turn={turn}
            events={said[i]?.data?.events ?? []}
            label={label(turn.agent)}
            last={turn.id === undoable?.id}
            actions={{
              busy: undo.isPending || accept.isPending || unrecover.isPending,
              onUndo: (turn) => undo.mutate({ turn, force: false }),
              onAccept: (turn) => accept.mutate(turn),
              onRecover: setRecovering,
              onUnrecover: (turn) => unrecover.mutate(turn),
            }}
          />
        ))}
      </div>
      <Composer
        running={running}
        disabled={!chosen || !!waits}
        placeholder={
          !chosen
            ? "No agent is installed"
            : waits
              ? undoable.status === "interrupted"
                ? `Recover turn ${undoable.id}, or keep what it left, first`
                : `Accept or undo turn ${undoable.id} first`
              : "What should change?"
        }
        onSend={(text) => request({ task: "said", text }, text)}
        onStop={() =>
          ask("/agent/stop", { method: "POST" }).catch((e) =>
            toast.error(e.message),
          )
        }
      >
        {last ? (
          <>
            <span className="text-xs text-muted-foreground">
              {label(last.agent)}
            </span>
            <Button
              type="button"
              size="xs"
              variant="ghost"
              disabled={running}
              onClick={() => begin()}
            >
              <MessageSquarePlus /> New conversation
            </Button>
          </>
        ) : chosen ? (
          <>
            <Select value={chosen.kind} onValueChange={choose}>
              <SelectTrigger size="sm" aria-label="Agent">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {installed.map((a) => (
                  <SelectItem key={a.kind} value={a.kind}>
                    {a.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Model key={chosen.kind} />
          </>
        ) : null}
      </Composer>
      <Recover
        turn={recovering}
        onClose={() => setRecovering(null)}
        onDone={refresh}
      />
      <AlertDialog open={!!forcing} onOpenChange={() => setForcing(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Undo it all the same?</AlertDialogTitle>
            <AlertDialogDescription>
              These files {forcing?.[1]}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() =>
                forcing && undo.mutate({ turn: forcing[0], force: true })
              }
            >
              Undo and lose them
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

function Model() {
  const { model, setModel } = useAgents();
  return (
    <Input
      aria-label="Model"
      placeholder="Its own model"
      className="h-8 w-44 text-xs"
      value={model}
      onChange={(e) => setModel(e.target.value)}
    />
  );
}
