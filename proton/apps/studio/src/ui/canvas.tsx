import type { AtomCanvas } from "@atom/canvas";
import {
  Canvas as Board,
  type Element,
  type Mode,
  type Pin,
  type Tile,
  type ToPage,
} from "@atom/canvas/react";
import { Button } from "@atom/ui/button";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Crosshair,
  Hand,
  Maximize,
  MessageSquare,
  MousePointer2,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "../agent-context";
import { ask, ServerError, send } from "../server";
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
  turn: number | null;
  state: "open" | "taken" | "done";
};

export function useNotes() {
  return useQuery({
    queryKey: ["notes"],
    queryFn: ({ signal }) => ask<Note[]>("/ui/notes", { signal }),
  });
}

/** Every screen of a role at once, live where it is in view. */
export function Canvas({ ui }: { ui: Ui }) {
  const roles = ui.people;
  const [role, setRole] = React.useState(
    () => localStorage.getItem(ROLE) ?? roles[0] ?? "",
  );
  const chosen = roles.includes(role) ? role : (roles[0] ?? "");
  const [mode, setMode] = React.useState<Mode>("move");
  const [selected, setSelected] = React.useState<string | null>(null);
  const board = React.useRef<AtomCanvas>(null);
  const [zoom, setZoom] = React.useState(0);
  const [picked, setPicked] = React.useState<{
    tile: string;
    element: Element;
  } | null>(null);
  const { data, error, isFetching } = useQuery({
    queryKey: ["ui", "canvas", chosen],
    queryFn: ({ signal }) =>
      ask<Screens>(`/ui/canvas?${new URLSearchParams({ role: chosen })}`, {
        signal,
      }),
    enabled: !!chosen && !!ui.settings.dev.trim(),
    // Until the UI has started.
    retry: 30,
    retryDelay: 2000,
  });
  const pictures = usePictures(ui, chosen);
  const all = useNotes().data;
  const notes = React.useMemo(
    () => (all ?? []).filter((n) => n.role === chosen),
    [all, chosen],
  );
  const [listing, setListing] = React.useState(false);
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
      })),
    [data, pictures],
  );
  if (!ui.settings.dev.trim())
    return <Say>Build the UI first: the canvas shows it running.</Say>;
  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b px-3 py-1.5 text-sm">
        <label className="flex items-center gap-1.5">
          <span className="text-muted-foreground">As</span>
          <select
            className="rounded-md border bg-background px-2 py-1"
            value={chosen}
            onChange={(e) => {
              setRole(e.target.value);
              localStorage.setItem(ROLE, e.target.value);
              setSelected(null);
            }}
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
            title="Move the board; click a screen to choose it"
            onClick={() => setMode("move")}
          >
            <Hand /> Move
          </Button>
          <Button
            size="sm"
            variant={mode === "use" ? "secondary" : "ghost"}
            aria-pressed={mode === "use"}
            title="Use the chosen screen as its person would"
            onClick={() => setMode("use")}
          >
            <MousePointer2 /> Use
          </Button>
          <Button
            size="sm"
            variant={mode === "point" ? "secondary" : "ghost"}
            aria-pressed={mode === "point"}
            title="Point at an element of the chosen screen"
            disabled={!selected}
            onClick={() => setMode("point")}
          >
            <Crosshair /> Point
          </Button>
          <Button
            size="sm"
            variant={listing ? "secondary" : "ghost"}
            aria-pressed={listing}
            onClick={() => {
              setListing(!listing);
              setPicked(null);
            }}
          >
            <MessageSquare /> Notes
            {notes.some((n) => n.state !== "done")
              ? ` · ${notes.filter((n) => n.state !== "done").length}`
              : ""}
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label="Zoom out"
            onClick={() => board.current?.zoom(0.8)}
          >
            <ZoomOut />
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label="Zoom in"
            onClick={() => board.current?.zoom(1.25)}
          >
            <ZoomIn />
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="w-14 tabular-nums"
            title="The screens at their own size"
            onClick={() => board.current?.zoomTo(1)}
          >
            {Math.round(zoom * 100)}%
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label="Show every screen"
            onClick={() => board.current?.fit()}
          >
            <Maximize />
          </Button>
        </div>
      </div>
      {error ? (
        <Say alert>{error.message}</Say>
      ) : !data ? (
        <Say>{isFetching ? "Finding what each screen shows…" : ""}</Say>
      ) : (
        <div className="relative flex min-h-0 grow">
          {outdated ? (
            <p
              role="alert"
              className="absolute inset-x-0 top-0 z-10 bg-destructive/10 px-4 py-2 text-sm text-destructive"
            >
              The app's screens run the canvas of another Proton. Stop the app
              and run it again from this Studio.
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
            onOutdated={() => setOutdated(true)}
            onPick={(tile, element) => {
              setPicked({ tile, element });
              setListing(false);
            }}
            onPin={() => {
              setPicked(null);
              setListing(true);
            }}
          />
          {listing && !picked ? (
            <Notes
              notes={notes}
              titles={Object.fromEntries(tiles.map((t) => [t.key, t.title]))}
              onClose={() => setListing(false)}
              onShow={(n) => {
                setSelected(n.screen);
                board.current?.fit(n.screen);
              }}
            />
          ) : null}
          {picked ? (
            <Picked
              {...picked}
              say={(m) => board.current?.say(m)}
              role={chosen}
              title={tiles.find((t) => t.key === picked.tile)?.title ?? ""}
              onClose={() => setPicked(null)}
            />
          ) : null}
        </div>
      )}
    </div>
  );
}

function Say({
  children,
  alert,
}: {
  children: React.ReactNode;
  alert?: boolean;
}) {
  return (
    <p
      role={alert ? "alert" : undefined}
      className={`p-6 text-sm ${alert ? "text-destructive" : "text-muted-foreground"}`}
    >
      {children}
    </p>
  );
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
  onClose,
}: {
  tile: string;
  role: string;
  title: string;
  element: Element;
  say: (m: ToPage) => void;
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
      {e.at && e.exact ? <Change element={e} say={say} /> : null}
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
                  disabled={n.state === "taken"}
                  onClick={() => remove.mutate(n.id)}
                >
                  Remove
                </Button>
              </div>
            </li>
          ))}
        </ol>
      )}
      {open.length ? (
        <Button
          size="sm"
          onClick={() =>
            agents.request(
              { task: "notes", ids: open.map((n) => n.id) },
              open.length === 1
                ? `Do what my note on ${titles[open[0].screen] ?? open[0].screen} says`
                : `Do what my ${open.length} notes on the screens say`,
            )
          }
        >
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
}: {
  element: Element;
  say: (m: ToPage) => void;
}) {
  // What the source says now: the element's, until a change is saved.
  const [base, setBase] = React.useState({ text: e.text, classes: e.classes });
  const [text, setText] = React.useState(e.text);
  const [classes, setClasses] = React.useState(e.classes);
  const [undoable, setUndoable] = React.useState(0);
  const changed = (e.leaf && text !== base.text) || classes !== base.classes;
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
      // Once more when the file changed between reading and writing it.
      for (let tries = 2; ; tries--) {
        const { text: before } = await ask<{ text: string }>(
          `/ui/source?at=${encodeURIComponent(at)}`,
        );
        const out = change(before, at, asked);
        if ("refused" in out) throw new Error(`Not written: ${out.refused}`);
        try {
          return await ask<{ file: string; undoable: number }>("/ui/edit", {
            body: { at, before, after: out.text },
          });
        } catch (err) {
          if (tries <= 1 || !(err instanceof ServerError && err.status === 409))
            throw err;
        }
      }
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
            className="rounded-md border bg-background px-2 py-1"
            value={text}
            onChange={(ev) => {
              setText(ev.target.value);
              say({ type: "try", ...where, text: ev.target.value });
            }}
          />
        </label>
      ) : null}
      <label className="grid gap-1">
        <span className="text-muted-foreground">Classes</span>
        <input
          className="rounded-md border bg-background px-2 py-1 font-mono text-xs"
          value={classes}
          onChange={(ev) => {
            setClasses(ev.target.value);
            say({ type: "try", ...where, classes: ev.target.value });
          }}
        />
      </label>
      {write.error ? (
        <p className="text-destructive">{write.error.message}</p>
      ) : null}
      {undo.error ? (
        <p className="text-destructive">{undo.error.message}</p>
      ) : null}
      <div className="flex gap-2">
        <Button size="sm" type="submit" disabled={!changed || write.isPending}>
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
