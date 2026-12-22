import type { AtomCanvas } from "@atom/canvas";
import {
  Canvas as Board,
  type Element,
  type Mode,
  type Pin,
  type Tile,
  type ToPage,
} from "@atom/canvas/react";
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
import { useNavigation } from "@atom/ui/navigation";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Crosshair,
  Hand,
  Maximize,
  MessageSquare,
  MousePointer2,
  Play,
  RotateCw,
  ScanEye,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "../agent-context";
import { CHECK } from "../next";
import { said, useRun, useStart } from "../running";
import { ask, send } from "../server";
import { keepView, loadView, view } from "../view";
import { Checks, wrong } from "./checks";
import { Structure, writeAt } from "./structure";
import { choose, chosen, GROUPS } from "./styles";
import type { Ui } from "./ui";

type Screens = {
  token: string;
  size: [number, number];
  person: string | null;
  screens: {
    id: string;
    title: string;
    src: string | null;
    why: string | null;
  }[];
};

const ROLE = "proton-canvas-role";

export type Note = {
  id: number;
  screen: string;
  role: string;
  at: string | null;
  selector: string;
  shows: string;
  text: string;
  state: "open" | "taken" | "done";
};

export function useNotes() {
  return useQuery({
    queryKey: ["notes"],
    queryFn: ({ signal }) => ask<Note[]>("/ui/notes", { signal }),
    // The agent says in the project's files when it has done one.
    refetchInterval: (q) =>
      q.state.data?.some((n) => n.state === "taken") ? 3000 : false,
  });
}

/** Every screen of a role at once, live where it is in view. */
export function Canvas({ ui }: { ui: Ui }) {
  const roles = ui.people;
  const [role, setRole] = React.useState(
    () => view().role ?? localStorage.getItem(ROLE) ?? roles[0] ?? "",
  );
  React.useEffect(() => {
    loadView().then((v) => v.role && setRole(v.role));
  }, []);
  const chosen = roles.includes(role) ? role : (roles[0] ?? "");
  const [mode, setMode] = React.useState<Mode>("move");
  const [selected, setSelected] = React.useState<string | null>(null);
  const board = React.useRef<AtomCanvas>(null);
  const [zoom, setZoom] = React.useState(0);
  const [picked, setPicked] = React.useState<{
    tile: string;
    element: Element;
  } | null>(null);
  const run = useRun();
  const start = useStart();
  const { data, error, isFetching, refetch } = useQuery({
    queryKey: ["ui", "canvas", chosen],
    queryFn: ({ signal }) =>
      ask<Screens>(`/ui/canvas?${new URLSearchParams({ role: chosen })}`, {
        signal,
      }),
    enabled: !!chosen && !!ui.settings.dev.trim(),
    // The news of the run says when the UI answers; this, should it not.
    retry: false,
    refetchInterval: (q) => (q.state.error && run.data?.on ? 3000 : false),
  });
  // A change typed and not saved is not dropped without asking.
  const dirty = React.useRef(false);
  const markDirty = React.useCallback((d: boolean) => {
    dirty.current = d;
  }, []);
  const [leaving, setLeaving] = React.useState<(() => void) | null>(null);
  const leave = React.useCallback((then: () => void) => {
    if (dirty.current) setLeaving(() => then);
    else then();
  }, []);
  const chooseRole = (to: string) =>
    leave(() => {
      setRole(to);
      localStorage.setItem(ROLE, to);
      keepView({ role: to });
      setSelected(null);
      // What was tried goes with the element it was tried on.
      setPicked(null);
    });
  const pictures = usePictures(ui, chosen);
  const all = useNotes().data;
  const notes = React.useMemo(
    () => (all ?? []).filter((n) => n.role === chosen),
    [all, chosen],
  );
  const [listing, setListing] = React.useState(false);
  // In the address, so that others can lead to it.
  const { search, navigate } = useNavigation();
  const checking = search.get("panel") === "check";
  const setChecking = (on: boolean) =>
    navigate(on ? `/ui${CHECK}` : "/ui?view=canvas", { scroll: false });
  const [outdated, setOutdated] = React.useState(false);
  const pins = React.useMemo<Pin[]>(
    () =>
      notes.map((n, i) => ({
        key: String(n.id),
        tile: n.screen,
        at: n.at,
        selector: n.selector,
        label: String(i + 1),
        done: n.state === "done",
      })),
    [notes],
  );
  const tiles = React.useMemo<Tile[]>(
    () =>
      (data?.screens ?? []).map((s) => ({
        key: s.id,
        title: s.title,
        src: s.src,
        why: s.why ?? undefined,
        picture: pictures[s.id] ?? null,
        alert: found(ui, s.id, chosen),
      })),
    [data, pictures, ui, chosen],
  );
  // The board where it was left for the role, once its screens are known.
  const looked = React.useRef("");
  React.useEffect(() => {
    if (!tiles.length || looked.current === chosen) return;
    looked.current = chosen;
    loadView().then((v) => {
      const left = v.boards?.[chosen];
      if (left) board.current?.look(left);
    });
  }, [chosen, tiles.length]);

  // A screen that went takes what was picked on it along.
  if (picked && data && !tiles.some((t) => t.key === picked.tile)) {
    dirty.current = false;
    setPicked(null);
  }

  // The tools by their keys, as in drawing programs; not while typing.
  const keys = React.useRef({ mode, selected, picked, listing });
  keys.current = { mode, selected, picked, listing };
  React.useEffect(() => {
    let held: Mode | null = null;
    const typing = (t: EventTarget | null) =>
      t instanceof HTMLElement &&
      !!t.closest("input, textarea, select, [contenteditable], [role=dialog]");
    const down = (ev: KeyboardEvent) => {
      if (ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.altKey) return;
      if (typing(ev.target)) return;
      const now = keys.current;
      const to: Record<string, () => void> = {
        h: () => setMode("move"),
        v: () => setMode("use"),
        p: () => now.selected && setMode("point"),
        c: () =>
          leave(() => {
            setListing(!now.listing);
            setPicked(null);
          }),
        escape: () => {
          if (now.picked) leave(() => setPicked(null));
          else if (now.listing) setListing(false);
          else if (now.mode !== "move") setMode("move");
          else setSelected(null);
        },
        " ": () => {
          if (ev.repeat || held || now.mode === "move") return;
          held = now.mode;
          setMode("move");
        },
      };
      const act = to[ev.key.toLowerCase()];
      if (!act) return;
      ev.preventDefault();
      act();
    };
    const up = (ev: KeyboardEvent) => {
      if (ev.key !== " " || !held) return;
      setMode(held);
      held = null;
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
    };
  }, [leave]);

  if (!ui.settings.dev.trim())
    return (
      <Say>Make the UI first, under Look: the canvas shows it running.</Say>
    );
  const failed = said(run.data?.heard.state ?? null, "failed");
  const missing = said(run.data?.heard.web ?? null, "missing");
  const denied = !!data?.screens.length && data.screens.every((s) => !s.src);
  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b px-3 py-1.5 text-sm">
        <label className="flex items-center gap-1.5">
          <span className="text-muted-foreground">As</span>
          <select
            className="rounded-md border bg-background px-2 py-1"
            value={chosen}
            onChange={(e) => chooseRole(e.target.value)}
          >
            {roles.map((r) => (
              <option key={r}>{r}</option>
            ))}
          </select>
        </label>
        {data?.person ? (
          <span className="text-muted-foreground">
            signed in as {data.person}
          </span>
        ) : null}
        <div className="ml-auto flex items-center gap-1">
          <Button
            size="sm"
            variant={mode === "move" ? "secondary" : "ghost"}
            aria-pressed={mode === "move"}
            title="Move the board; click a screen to choose it (H, or hold Space)"
            onClick={() => setMode("move")}
          >
            <Hand /> Move
          </Button>
          <Button
            size="sm"
            variant={mode === "use" ? "secondary" : "ghost"}
            aria-pressed={mode === "use"}
            title="Use the chosen screen as its person would (V)"
            onClick={() => setMode("use")}
          >
            <MousePointer2 /> Use
          </Button>
          <Button
            size="sm"
            variant={mode === "point" ? "secondary" : "ghost"}
            aria-pressed={mode === "point"}
            title="Point at an element of the chosen screen (P)"
            disabled={!selected}
            onClick={() => setMode("point")}
          >
            <Crosshair /> Point
          </Button>
          <Button
            size="sm"
            variant={listing ? "secondary" : "ghost"}
            aria-pressed={listing}
            title="The notes for the agent (C)"
            onClick={() =>
              leave(() => {
                setListing(!listing);
                setPicked(null);
              })
            }
          >
            <MessageSquare /> Notes
            {notes.some((n) => n.state !== "done")
              ? ` · ${notes.filter((n) => n.state !== "done").length}`
              : ""}
          </Button>
          <Button
            size="sm"
            variant={checking ? "secondary" : "ghost"}
            aria-pressed={checking}
            title="What a browser finds of each screen"
            onClick={() => setChecking(!checking)}
          >
            <ScanEye /> Check
            {wrong(ui).size ? ` · ${wrong(ui).size}` : ""}
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label="Zoom out"
            disabled={!data}
            onClick={() => board.current?.zoom(0.8)}
          >
            <ZoomOut />
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label="Zoom in"
            disabled={!data}
            onClick={() => board.current?.zoom(1.25)}
          >
            <ZoomIn />
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="w-14 tabular-nums"
            title="The screens at their own size"
            disabled={!data}
            onClick={() => board.current?.zoomTo(1)}
          >
            {data ? `${Math.round(zoom * 100)}%` : "–"}
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label="Show every screen"
            disabled={!data}
            onClick={() => board.current?.fit()}
          >
            <Maximize />
          </Button>
        </div>
      </div>
      <div className="flex min-h-0 grow">
        <div className="flex min-w-0 grow flex-col">
          {error && run.data && !run.data.on ? (
            <Say
              action={
                <Button
                  size="sm"
                  disabled={start.isPending}
                  onClick={() => start.mutate()}
                >
                  <Play /> Start the app
                </Button>
              }
            >
              The app is not running. Its screens show here, live, once it runs.
            </Say>
          ) : error && (failed || missing) ? (
            <Say
              alert
              action={
                <Button
                  size="sm"
                  variant="outline"
                  disabled={start.isPending}
                  onClick={() => start.mutate()}
                >
                  <RotateCw /> Try again
                </Button>
              }
            >
              {failed
                ? `The app does not run: ${failed}`
                : `The app's UI does not run: ${missing}`}
            </Say>
          ) : error && run.data?.on ? (
            <Say>
              The app is starting. Its screens show when its UI answers.
            </Say>
          ) : error ? (
            <Say
              alert
              action={
                <Button size="sm" variant="outline" onClick={() => refetch()}>
                  <RotateCw /> Try again
                </Button>
              }
            >
              {error.message}
            </Say>
          ) : !data ? (
            <Say>{isFetching ? "Finding what each screen shows…" : ""}</Say>
          ) : data.screens.length === 0 ? (
            <Say>
              {data.person
                ? `Nobody with the role ${chosen} opens a screen of this UI.`
                : `Nobody with the role ${chosen} is in the seeds, so nobody shows its screens. Choose another role above, or seed a person with it.`}
            </Say>
          ) : (
            <div className="relative flex min-h-0 grow">
              {outdated ? (
                <p
                  role="alert"
                  className="absolute inset-x-0 top-0 z-10 bg-destructive/10 px-4 py-2 text-sm text-destructive"
                >
                  The app's screens run the canvas of another Proton. Stop the
                  app and run it again from this Studio.
                </p>
              ) : denied ? (
                <p className="absolute inset-x-0 top-0 z-10 bg-muted px-4 py-2 text-sm text-muted-foreground">
                  {chosen} may open none of these screens: each says why.
                </p>
              ) : null}
              <Board
                ref={board}
                className="min-h-0 grow"
                label={`The screens as ${chosen}`}
                tiles={tiles}
                token={data.token}
                size={data.size}
                mode={mode}
                pins={pins}
                selected={selected}
                onSelect={(key) => {
                  setSelected(key);
                  if (!key && mode !== "move") setMode("move");
                }}
                onZoom={setZoom}
                onView={(v) =>
                  keepView({ boards: { ...view().boards, [chosen]: v } })
                }
                onOutdated={() => setOutdated(true)}
                onPick={(tile, element) =>
                  leave(() => {
                    setPicked({ tile, element });
                    setListing(false);
                  })
                }
                onPin={() =>
                  leave(() => {
                    setPicked(null);
                    setListing(true);
                  })
                }
              />
              {listing && !picked ? (
                <Notes
                  notes={notes}
                  titles={Object.fromEntries(
                    tiles.map((t) => [t.key, t.title]),
                  )}
                  onClose={() => setListing(false)}
                  onShow={(n) => {
                    setSelected(n.screen);
                    board.current?.fit(n.screen);
                  }}
                />
              ) : null}
              {picked ? (
                <Picked
                  // Each element its own: nothing typed for one shows on another.
                  key={`${chosen}|${picked.tile}|${picked.element.at ?? ""}|${picked.element.selector}`}
                  {...picked}
                  say={(m) => board.current?.say(m)}
                  role={chosen}
                  title={tiles.find((t) => t.key === picked.tile)?.title ?? ""}
                  onDirty={markDirty}
                  onClose={() => leave(() => setPicked(null))}
                />
              ) : null}
            </div>
          )}
        </div>
        {checking ? (
          <Checks
            ui={ui}
            onShow={(id) => {
              if (!tiles.some((t) => t.key === id)) return;
              setSelected(id);
              board.current?.fit(id);
            }}
            onClose={() => setChecking(false)}
          />
        ) : null}
      </div>
      <AlertDialog
        open={!!leaving}
        onOpenChange={(open) => !open && setLeaving(null)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Drop the change?</AlertDialogTitle>
            <AlertDialogDescription>
              The change to this element is not saved. Dropping it puts the
              element back as its source says.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Keep it</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                dirty.current = false;
                leaving?.();
                setLeaving(null);
              }}
            >
              Drop it
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

function Say({
  children,
  alert,
  action,
}: {
  children: React.ReactNode;
  alert?: boolean;
  /** What to do about it. */
  action?: React.ReactNode;
}) {
  return (
    <div className="grid justify-items-start gap-3 p-6 text-sm">
      <p
        role={alert ? "alert" : undefined}
        className={alert ? "text-destructive" : "text-muted-foreground"}
      >
        {children}
      </p>
      {action}
    </div>
  );
}

/** How many problems the last check found of a screen, as the role. */
function found(ui: Ui, screen: string, role: string) {
  const n = ui.report
    .filter((v) => v.screen === screen && v.role.split(", ").includes(role))
    .reduce((all, v) => all + v.problems.length, 0);
  return n ? `${n} ${n === 1 ? "problem" : "problems"}` : undefined;
}

/** What the last check saw of each screen, as someone with the role. */
function usePictures(ui: Ui, role: string) {
  const visits = ui.report.filter(
    (v) => v.picture && v.role.split(", ").includes(role),
  );
  const key = visits.map((v) => `${v.screen}:${v.role}`).join(" ");
  const [urls, setUrls] = React.useState<Record<string, string>>({});
  // biome-ignore lint/correctness/useExhaustiveDependencies: the key says which
  React.useEffect(() => {
    const made: string[] = [];
    let gone = false;
    (async () => {
      const out: Record<string, string> = {};
      for (const v of visits) {
        if (out[v.screen]) continue;
        const of = new URLSearchParams({ screen: v.screen, role: v.role });
        const r = await send(`/ui/picture?${of}`).catch(() => null);
        if (!r?.ok) continue;
        const url = URL.createObjectURL(await r.blob());
        made.push(url);
        out[v.screen] = url;
      }
      if (!gone) setUrls(out);
    })();
    return () => {
      gone = true;
      for (const u of made) URL.revokeObjectURL(u);
    };
  }, [key]);
  return urls;
}

/** What was pointed at: where it is written, and what it is. */
function Picked({
  tile,
  role,
  title,
  element: e,
  say,
  onDirty,
  onClose,
}: {
  tile: string;
  role: string;
  title: string;
  element: Element;
  say: (m: ToPage) => void;
  /** Whether a change is typed and not saved. */
  onDirty: (dirty: boolean) => void;
  onClose: () => void;
}) {
  const [text, setText] = React.useState("");
  const client = useQueryClient();
  const add = useMutation({
    mutationFn: () =>
      ask("/ui/notes", {
        body: {
          id: 0,
          screen: tile,
          role,
          at: e.at,
          selector: e.selector,
          shows: e.text,
          text,
        },
      }),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["notes"] });
      onClose();
    },
  });
  const { data, error } = useQuery({
    queryKey: ["ui", "source", e.at],
    queryFn: ({ signal }) =>
      ask<{ file: string; line: number; from: number; lines: string[] }>(
        `/ui/source?${new URLSearchParams({ at: e.at ?? "" })}`,
        { signal },
      ),
    enabled: !!e.at,
  });
  return (
    <aside
      aria-label="What you pointed at"
      className="grid w-80 shrink-0 content-start gap-3 overflow-y-auto border-l bg-card p-4 text-sm"
    >
      <header className="flex items-start gap-2">
        <div className="grow">
          <h2 className="font-semibold">
            {e.field
              ? `The ${e.field}`
              : e.text
                ? `“${e.text.slice(0, 40)}”`
                : `A ${e.tag}`}
          </h2>
          <p className="text-muted-foreground">on {title}</p>
        </div>
        <Button
          size="icon"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X />
        </Button>
      </header>
      {e.at ? (
        error ? (
          <p className="text-destructive">{error.message}</p>
        ) : data ? (
          <figure className="grid gap-1">
            <figcaption className="text-muted-foreground">
              {data.file}, line {data.line}
              {e.exact ? "" : " (the nearest element written in the source)"}
            </figcaption>
            <pre className="overflow-x-auto rounded-md border bg-muted/40 p-2 font-mono text-xs leading-5">
              {data.lines.map((l, i) => (
                <div
                  key={`${data.from + i}`}
                  className={data.from + i === data.line ? "bg-primary/10" : ""}
                >
                  {l || " "}
                </div>
              ))}
            </pre>
          </figure>
        ) : null
      ) : (
        <p className="text-muted-foreground">
          The page does not say where this is written. It is found again by{" "}
          <code className="break-all font-mono text-xs">{e.selector}</code>.
        </p>
      )}
      {e.at && e.exact ? (
        <Change element={e} say={say} onDirty={onDirty} onGone={onClose} />
      ) : null}
      <form
        className="grid gap-2"
        onSubmit={(ev) => {
          ev.preventDefault();
          if (text.trim()) add.mutate();
        }}
      >
        <label className="grid gap-1">
          <span className="font-medium">A note for the agent</span>
          <textarea
            className="min-h-20 rounded-md border bg-background p-2"
            placeholder="What should change here?"
            value={text}
            onChange={(ev) => setText(ev.target.value)}
            onKeyDown={(ev) => {
              if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey)) {
                ev.preventDefault();
                if (text.trim()) add.mutate();
              }
            }}
          />
        </label>
        {add.error ? (
          <p className="text-destructive">{add.error.message}</p>
        ) : null}
        <Button
          size="sm"
          type="submit"
          disabled={!text.trim() || add.isPending}
        >
          Add the note
        </Button>
      </form>
    </aside>
  );
}

const STATE = { open: "", taken: "The agent is on it", done: "Done" };

/** The notes of a role, to send to the agent together. */
function Notes({
  notes,
  titles,
  onClose,
  onShow,
}: {
  notes: Note[];
  titles: Record<string, string>;
  onClose: () => void;
  onShow: (n: Note) => void;
}) {
  const agents = useAgents();
  const client = useQueryClient();
  const open = notes.filter((n) => n.state === "open");
  const send = (notes: Note[]) =>
    agents.request({ task: "notes", ids: notes.map((n) => n.id) });
  const remove = useMutation({
    mutationFn: (id: number) => ask(`/ui/notes/${id}`, { method: "DELETE" }),
    onSuccess: () => client.invalidateQueries({ queryKey: ["notes"] }),
  });
  return (
    <aside
      aria-label="Notes"
      className="grid w-80 shrink-0 content-start gap-3 overflow-y-auto border-l bg-card p-4 text-sm"
    >
      <header className="flex items-center gap-2">
        <h2 className="grow font-semibold">Notes</h2>
        <Button
          size="icon"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X />
        </Button>
      </header>
      {notes.length === 0 ? (
        <p className="text-muted-foreground">
          Choose a screen, then Point at what should change.
        </p>
      ) : (
        <ol className="grid gap-2">
          {notes.map((n, i) => (
            <li
              key={n.id}
              className={`grid gap-1 rounded-md border p-2 ${n.state === "done" ? "opacity-60" : ""}`}
            >
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <span className="font-semibold text-foreground">{i + 1}</span>
                <button
                  type="button"
                  className="grow text-left underline-offset-2 hover:underline"
                  onClick={() => onShow(n)}
                >
                  {titles[n.screen] ?? n.screen}
                </button>
                {STATE[n.state] ? <span>{STATE[n.state]}</span> : null}
              </div>
              <p className="whitespace-pre-wrap">{n.text}</p>
              <div>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => remove.mutate(n.id)}
                >
                  Remove
                </Button>
                {n.state === "open" ? null : (
                  <Button size="sm" variant="ghost" onClick={() => send([n])}>
                    Ask again
                  </Button>
                )}
              </div>
            </li>
          ))}
        </ol>
      )}
      {open.length ? (
        <Button size="sm" onClick={() => send(open)}>
          Send {open.length === 1 ? "it" : `${open.length}`} to the agent
        </Button>
      ) : null}
    </aside>
  );
}

/** Change the element where it is written: seen at once, written on Save. */
function Change({
  element: e,
  say,
  onDirty,
  onGone,
}: {
  element: Element;
  say: (m: ToPage) => void;
  onDirty: (dirty: boolean) => void;
  /** The element is no longer where it was picked. */
  onGone: () => void;
}) {
  // What the source says now: the element's, until a change is saved.
  const [base, setBase] = React.useState({ text: e.text, classes: e.classes });
  const [text, setText] = React.useState(e.text);
  const [classes, setClasses] = React.useState(e.classes);
  const [undoable, setUndoable] = React.useState(0);
  // What of it the source lets be changed, and why not, before anything is
  // typed: the editor is asked as it will be on Save.
  const can = useQuery({
    queryKey: ["ui", "editable", e.at, base.text, base.classes],
    queryFn: async ({ signal }) => {
      const at = e.at ?? "";
      const [{ change, copy }, { text: source }] = await Promise.all([
        import("@atom/canvas/source"),
        ask<{ text: string }>(`/ui/source?${new URLSearchParams({ at })}`, {
          signal,
        }),
      ]);
      const why = (c: Parameters<typeof change>[2]) => {
        const out = change(source, at, c);
        return "refused" in out ? out.refused : null;
      };
      const picked = copy(source, at);
      return {
        picked: "refused" in picked ? undefined : picked.text,
        text: why({ text: "x", was: base.text }),
        classes: why({ classes: "x" }),
      };
    },
    enabled: !!e.at,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const look = (to: string) => {
    setClasses(to);
    say({ type: "try", ...where, classes: to });
  };
  const changed = (e.leaf && text !== base.text) || classes !== base.classes;
  React.useEffect(() => onDirty(changed), [changed, onDirty]);
  React.useEffect(() => () => onDirty(false), [onDirty]);
  const where = { key: "change", at: e.at, selector: e.selector };
  // Put back what was tried when the panel goes.
  React.useEffect(() => () => say({ type: "untry" }), [say]);
  const write = useMutation({
    mutationFn: async () => {
      const at = e.at;
      if (!at)
        throw new Error(
          "Not written: the page does not say where this element is written",
        );
      // The parser comes only with the first change.
      const { change } = await import("@atom/canvas/source");
      const asked = {
        ...(e.leaf && text !== base.text ? { text, was: base.text } : {}),
        ...(classes !== base.classes ? { classes } : {}),
      };
      return writeAt(
        at,
        (before) => change(before, at, asked),
        can.data?.picked,
      );
    },
    onSuccess: (r) => {
      say({ type: "forget" });
      setBase({ text, classes });
      setUndoable(r.undoable);
      toast.success(`Written to ${r.file}`);
    },
  });
  const undo = useMutation({
    mutationFn: () =>
      ask<{ file: string; undoable: number }>("/ui/edit/undo", {
        method: "POST",
      }),
    onSuccess: (r) => {
      setUndoable(r.undoable);
      // What was before it is not known here: the element is as it was first.
      if (!r.undoable) {
        setBase({ text: e.text, classes: e.classes });
        setText(e.text);
        setClasses(e.classes);
      }
      toast.success(`Put back ${r.file}`);
    },
  });
  return (
    <form
      className="grid gap-2 border-y py-3"
      onSubmit={(ev) => {
        ev.preventDefault();
        if (changed) write.mutate();
      }}
    >
      <span className="font-medium">Change it here</span>
      {e.leaf ? (
        <label className="grid gap-1">
          <span className="text-muted-foreground">Text</span>
          <input
            className="rounded-md border bg-background px-2 py-1 disabled:opacity-60"
            value={text}
            disabled={!!can.data?.text}
            onChange={(ev) => {
              setText(ev.target.value);
              say({ type: "try", ...where, text: ev.target.value });
            }}
          />
          {can.data?.text ? (
            <span className="text-xs text-muted-foreground">
              Not here: {can.data.text}. A note can ask the agent.
            </span>
          ) : null}
        </label>
      ) : null}
      {can.data?.classes ? (
        <p className="text-xs text-muted-foreground">
          Its look is not changed here: {can.data.classes}. A note can ask the
          agent.
        </p>
      ) : (
        <>
          <Looks classes={classes} onChange={look} />
          <label className="grid gap-1">
            <span className="text-muted-foreground">Classes</span>
            <input
              className="rounded-md border bg-background px-2 py-1 font-mono text-xs"
              value={classes}
              onChange={(ev) => look(ev.target.value)}
            />
          </label>
        </>
      )}
      {e.at ? (
        <Structure
          at={e.at}
          disabled={changed}
          onWritten={setUndoable}
          onGone={onGone}
        />
      ) : null}
      {write.error ? (
        <p className="text-destructive">{write.error.message}</p>
      ) : null}
      {undo.error ? (
        <p className="text-destructive">{undo.error.message}</p>
      ) : null}
      <div className="flex gap-2">
        <Button
          size="sm"
          type="submit"
          disabled={
            !changed || write.isPending || can.data?.picked === undefined
          }
        >
          Save
        </Button>
        <Button
          size="sm"
          variant="ghost"
          type="button"
          disabled={!changed}
          onClick={() => {
            setText(base.text);
            setClasses(base.classes);
            say({ type: "untry" });
          }}
        >
          Cancel
        </Button>
        {undoable ? (
          <Button
            size="sm"
            variant="ghost"
            type="button"
            className="ml-auto"
            disabled={undo.isPending}
            onClick={() => undo.mutate()}
          >
            Undo
          </Button>
        ) : null}
      </div>
    </form>
  );
}

/** The look by its parts, each a choice of the theme's classes. */
function Looks({
  classes,
  onChange,
}: {
  classes: string;
  onChange: (classes: string) => void;
}) {
  return (
    <div className="grid gap-1.5">
      {GROUPS.map((g) => {
        const now = chosen(classes, g);
        return (
          <div key={g.key} className="flex items-center gap-2">
            <span className="w-16 shrink-0 text-xs text-muted-foreground">
              {g.label}
            </span>
            {/* biome-ignore lint/a11y/useSemanticElements: buttons that toggle, as a group */}
            <div
              role="group"
              aria-label={g.label}
              className="flex flex-wrap gap-1"
            >
              {g.choices.map((c) => {
                const on = now === c.value;
                return (
                  <button
                    key={c.value}
                    type="button"
                    title={c.value}
                    aria-pressed={on}
                    onClick={() =>
                      onChange(choose(classes, g, on ? null : c.value))
                    }
                    className={`grid h-6 min-w-6 place-items-center rounded border px-1 text-[11px] ${
                      on
                        ? "border-primary ring-2 ring-primary/30"
                        : "hover:bg-muted"
                    }`}
                  >
                    {g.swatch ? (
                      <span
                        aria-hidden
                        className="size-3.5 rounded-sm border"
                        style={{
                          background: `var(--${c.value.replace(/^(bg|text)-/, "")})`,
                        }}
                      />
                    ) : (
                      c.label
                    )}
                    {g.swatch ? (
                      <span className="sr-only">{c.label}</span>
                    ) : null}
                  </button>
                );
              })}
            </div>
          </div>
        );
      })}
    </div>
  );
}
