import { Button } from "@atom/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@atom/ui/dialog";
import { useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import * as React from "react";
import { useAgents } from "../agent-context";
import { ask, send } from "../server";
import { StatusIcon } from "../status";
import type { Part } from "../wizard";
import { useWork } from "../work";
import { turn } from "./turn";
import type { Ui, Visit } from "./ui";

/** The screens the agent makes: as planned, or as they would be. */
export const planned = (ui: Ui) => ui.plan ?? ui.suggested;

/** Those the rules call for that are not among them. */
export const leftOut = (ui: Ui) => {
  const ids = new Set(planned(ui).map((s) => s.id));
  return ui.suggested.filter((s) => !ids.has(s.id));
};

/** Every screen, how it stands and why, with what a browser saw of it. */
export function ScreenList({
  ui,
  choose,
  onShow,
}: {
  ui: Ui;
  /** Screens can be left out, and taken again. */
  choose?: boolean;
  onShow?: (id: string) => void;
}) {
  const { agents } = useAgents();
  const [seen, setSeen] = React.useState<Visit | null>(null);
  const change = useWork((change: { do: "add" | "remove"; id: string }) =>
    turn.add([`the screen ${change.id}`], () =>
      ask("/ui/screens", { body: change }),
    ),
  );
  const parts = new Map(ui.made.map((p) => [p.name, p]));
  const left = leftOut(ui);
  const listed = [
    ...(parts.has(ui.sign_in) ? [{ id: ui.sign_in, title: "Sign in" }] : []),
    ...planned(ui),
  ];
  // To look through, those with something to do come first; to choose from,
  // each stays where it is.
  if (!choose)
    listed.sort(
      (a, b) =>
        Number(parts.get(b.id)?.stands === "invalid") -
        Number(parts.get(a.id)?.stands === "invalid"),
    );
  // Not under the hands of an agent that makes them.
  const free = choose && agents !== "working";
  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-3 text-sm">
      <ul aria-label="Screens" className="grid grid-cols-[minmax(0,1fr)]">
        {listed.map(({ id, title }) => (
          <Row
            key={id}
            title={title}
            part={parts.get(id)}
            visits={ui.report.filter((v) => v.screen === id)}
            working={agents === "working"}
            onShow={onShow && id !== ui.sign_in ? () => onShow(id) : undefined}
            onSee={setSeen}
          >
            {free && id !== ui.sign_in ? (
              <Button
                size="xs"
                variant="ghost"
                aria-label={`Leave out ${title}`}
                disabled={change.isPending}
                onClick={() => change.mutate({ do: "remove", id })}
              >
                Leave out
              </Button>
            ) : null}
          </Row>
        ))}
      </ul>
      {free && left.length ? (
        <section className="grid gap-1 border-t pt-3">
          <h3 className="font-medium">Left out</h3>
          <ul aria-label="Left out">
            {left.map(({ id, title }) => (
              <li key={id} className="flex items-center gap-2 py-0.5">
                <span className="grow text-muted-foreground">{title}</span>
                <Button
                  size="xs"
                  variant="outline"
                  aria-label={`Add ${title}`}
                  disabled={change.isPending}
                  onClick={() => change.mutate({ do: "add", id })}
                >
                  Add
                </Button>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
      <Dialog open={!!seen} onOpenChange={() => setSeen(null)}>
        <DialogContent className="sm:max-w-5xl" aria-describedby={undefined}>
          <DialogHeader>
            <DialogTitle>
              What {seen?.person} saw, as {seen?.role}
            </DialogTitle>
          </DialogHeader>
          {seen ? <Picture visit={seen} /> : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

function Row({
  title,
  part = { name: title, stands: "missing", why: [] },
  visits,
  working,
  onShow,
  onSee,
  children,
}: {
  title: string;
  part?: Part;
  visits: Visit[];
  working: boolean;
  onShow?: () => void;
  onSee: (v: Visit) => void;
  children: React.ReactNode;
}) {
  const [open, setOpen] = React.useState(false);
  const { stands, why } = part;
  const pictures = visits.filter((v) => v.picture);
  // Of a role that opened nothing, the reasons say so already.
  const notes = visits
    .filter((v) => v.path)
    .flatMap((v) => v.notes.map((n) => `As ${v.role}: ${n}`));
  const more = why.length + pictures.length + notes.length > 0;
  const wrong = visits.some((v) => v.problems.length > 0);
  const [status, says] =
    stands === "valid"
      ? (["good", "Holds"] as const)
      : stands === "missing"
        ? (["quiet", "Not checked yet"] as const)
        : stands === "stale"
          ? (["none", "Held before the last change"] as const)
          : // An agent at work may be about to mend it.
            wrong && !working
            ? (["bad", "Has problems"] as const)
            : (["wait", "Does not hold yet"] as const);
  return (
    <li className="grid grid-cols-[minmax(0,1fr)] gap-1">
      <div className="flex items-center gap-2">
        <button
          type="button"
          aria-expanded={more ? open : undefined}
          disabled={!more && !onShow}
          className="flex min-w-0 grow items-center gap-2 rounded-md px-1.5 py-1 text-left enabled:hover:bg-muted"
          onClick={() => {
            setOpen(!open);
            onShow?.();
          }}
        >
          <StatusIcon status={status} label={says} />
          <span className="shrink-0">{title}</span>
          {why.length && !open ? (
            <span className="min-w-0 truncate text-muted-foreground">
              {why[0]}
              {why.length > 1 ? `, and ${why.length - 1} more` : ""}
            </span>
          ) : null}
          {more ? (
            <ChevronRight
              aria-hidden
              className={`ml-auto size-4 shrink-0 text-muted-foreground ${open ? "rotate-90" : ""}`}
            />
          ) : null}
        </button>
        {children}
      </div>
      {open && more ? (
        <div className="mb-2 ml-7.5 grid justify-items-start gap-1.5">
          {[...why, ...notes].map((w) => (
            <p key={w} className="break-words text-muted-foreground">
              {w}
            </p>
          ))}
          {pictures.length ? (
            <p className="flex flex-wrap items-center gap-1">
              See it as
              {pictures.map((v) => (
                <Button
                  key={v.role}
                  size="xs"
                  variant="outline"
                  title={`What ${v.person} saw`}
                  onClick={() => onSee(v)}
                >
                  {v.role}
                </Button>
              ))}
            </p>
          ) : null}
        </div>
      ) : null}
    </li>
  );
}

function Picture({ visit: v }: { visit: Visit }) {
  const { data, error } = useQuery({
    queryKey: ["ui", "picture", v.screen, v.role],
    queryFn: async ({ signal }) => {
      const of = new URLSearchParams({ screen: v.screen, role: v.role });
      const response = await send(`/ui/picture?${of}`, { signal });
      if (!response.ok) throw new Error((await response.json()).error);
      return response.blob();
    },
    gcTime: 0,
  });
  const [url, setUrl] = React.useState<string>();
  React.useEffect(() => {
    if (!data) return;
    const url = URL.createObjectURL(data);
    setUrl(url);
    return () => URL.revokeObjectURL(url);
  }, [data]);
  if (error) return <p className="text-destructive">{error.message}</p>;
  return url ? (
    <img
      src={url}
      alt={`${v.screen} as ${v.role}`}
      className="max-h-[70vh] w-full rounded-md border object-contain"
    />
  ) : null;
}
