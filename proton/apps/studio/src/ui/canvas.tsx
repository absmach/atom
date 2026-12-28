import {
  type AtomCanvas,
  Canvas as Board,
  type Mode,
  type Pin,
  type Tile,
} from "@atom/canvas/react";
import { Bar } from "@atom/canvas/react-editor";
import { Button } from "@atom/ui/button";
import { useNavigation } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  MessageSquare,
  Palette,
  PanelRightOpen,
  Play,
  RotateCw,
  ScanEye,
  X,
} from "lucide-react";
import * as React from "react";
import { useAgents } from "../agent-context";
import { said, useRun, useStart } from "../running";
import { ask, send } from "../server";
import { keepView, loadView, view } from "../view";
import { useViewAs } from "../view-as";
import { useView } from "../views";
import { Checks, wrong } from "./checks";
import { Panel, Tools, useEditing } from "./editing";
import { Find } from "./find";
import { ThemePanel } from "./theme";
import type { Ui } from "./ui";

type Screens = {
  token: string;
  size: [number, number];
  person: { identifier: string; name: string; roles: string[] } | null;
  /** Whether the UI is styled with Tailwind's classes. */
  tailwind: boolean;
  screens: {
    id: string;
    title: string;
    src: string | null;
    why: string | null;
  }[];
};

const ROLE = "proton-canvas-role";
/** How many people are offered here: the Run tab has all of them. */
const FEW = 12;

/** Where each role's board was left, for as long as this window is open: a
 * new one begins with every screen in view. */
const BOARDS = new Map<string, AtomCanvas["view"]>();

const MODES: Mode[] = ["edit", "use", "move"];

/** The board's own parts, in Studio's colors. */
const THEME = {
  "--canvas-accent": "var(--primary)",
  "--canvas-alert": "var(--destructive)",
  "--canvas-background": "var(--muted)",
  "--canvas-card": "var(--card)",
  "--canvas-foreground": "var(--foreground)",
  "--canvas-hover": "var(--muted)",
  "--canvas-line": "var(--border)",
  "--canvas-muted": "var(--muted-foreground)",
} as React.CSSProperties;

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

/** Every screen at once as a role or a person sees them, live where they are
 * in view. */
export function Canvas({ ui }: { ui: Ui }) {
  const roles = ui.people;
  const [role, setRole] = React.useState(
    () => view().role ?? localStorage.getItem(ROLE) ?? roles[0] ?? "",
  );
  React.useEffect(() => {
    loadView().then((v) => {
      if (v.role) setRole(v.role);
      setOpen(v.element ?? true);
    });
  }, []);
  // The panel of the picked element, which can be put away.
  const [open, setOpen] = React.useState(() => view().element ?? true);
  const showElement = (element: boolean) => {
    keepView({ element });
    setOpen(element);
  };
  const [person, setPerson] = useViewAs();
  const [mode, setMode] = React.useState<Mode>("edit");
  const [selected, setSelected] = React.useState<string | null>(null);
  const [board, setBoard] = React.useState<AtomCanvas | null>(null);
  // What is changed or noted meanwhile would be on what an agent replaces.
  const agents = useAgents();
  const locked = agents.agents === "working";
  const run = useRun();
  const start = useStart();
  const people = run.data?.heard.people ?? [];
  const someone = people.find((p) => p.identifier === person);
  const played = roles.includes(role) ? role : (roles[0] ?? "");
  /** Whose board it is, as the server takes it. */
  const eyes = new URLSearchParams(
    someone ? { person: someone.identifier } : { role: played },
  ).toString();
  const seer = someone?.name ?? played;
  const { data, error, isFetching, refetch } = useQuery({
    queryKey: ["ui", "canvas", eyes],
    queryFn: ({ signal }) => ask<Screens>(`/ui/canvas?${eyes}`, { signal }),
    enabled: (!!someone || !!played) && !!ui.settings.dev.trim(),
    // The news of the run says when the UI answers; this, should it not.
    retry: false,
    refetchInterval: (q) => (q.state.error && run.data?.on ? 3000 : false),
  });
  const choose = (to: string) => {
    // The list says so while the choice is not among its own yet.
    if (!to) return;
    const of = new URLSearchParams(to);
    const role = of.get("role");
    setPerson(of.get("person") ?? undefined);
    if (role !== null) {
      setRole(role);
      localStorage.setItem(ROLE, role);
      keepView({ role });
    }
    setSelected(null);
  };
  // What is noted of a person's screen is of the role they have there.
  const chosen = someone
    ? (data?.person?.roles.findLast((r) => roles.includes(r)) ?? played)
    : played;
  const pictures = usePictures(ui, chosen);
  const all = useNotes().data;
  const notes = React.useMemo(
    () => (all ?? []).filter((n) => n.role === chosen),
    [all, chosen],
  );
  const [listing, setListing] = React.useState(false);
  // In the address, so that others can lead to it.
  const { navigate } = useNavigation();
  const panel = useView();
  const checking = panel === "check";
  const setPanel = (to: "check" | "theme" | null) =>
    navigate(`/app?view=${to ?? "screens"}`, { scroll: false });
  const editing = useEditing(board, !!data?.tailwind, chosen);
  const picked = editing.state?.element ?? null;
  // What is written here makes the pictures old.
  const client = useQueryClient();
  const { undoable, redoable, unsaved } = editing.state ?? {};
  const steps = `${undoable} ${redoable} ${unsaved}`;
  // biome-ignore lint/correctness/useExhaustiveDependencies: the steps say when
  React.useEffect(() => {
    client.invalidateQueries({ queryKey: ["ui"], exact: true });
  }, [steps, client]);
  // The element takes the place of the notes.
  const ref = picked?.ref;
  React.useEffect(() => {
    if (ref !== undefined) setListing(false);
  }, [ref]);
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
        working: n.state === "taken",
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
        dated: ui.made.find((p) => p.name === s.id)?.stands !== "valid",
        alert: found(ui, s.id, chosen),
      })),
    [data, pictures, ui, chosen],
  );
  // The board where it was left for the role, once its screens are known.
  const looked = React.useRef("");
  React.useEffect(() => {
    if (!board || !tiles.length || looked.current === eyes) return;
    looked.current = eyes;
    const left = BOARDS.get(eyes);
    if (left) board.look(left);
  }, [eyes, tiles.length, board]);

  // The tools by their keys, as in drawing programs; not while typing.
  const keys = React.useRef({ mode, picked, listing, editing });
  keys.current = { mode, picked, listing, editing };
  React.useEffect(() => {
    const typing = (t: EventTarget | null) =>
      t instanceof HTMLElement &&
      !!t.closest("input, textarea, select, [contenteditable], [role=dialog]");
    const down = (ev: KeyboardEvent) => {
      if (ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.altKey) return;
      // Inside a custom element, what is typed in is found along the path.
      if (typing(ev.composedPath()[0])) return;
      const now = keys.current;
      const to: Record<string, () => void> = {
        v: () => setMode("edit"),
        u: () => setMode("use"),
        h: () => setMode("move"),
        c: () => setListing(!now.listing),
        escape: () => {
          if (now.listing) setListing(false);
          else if (now.picked) now.editing.editor?.goto("none");
          else if (now.mode !== "edit") setMode("edit");
          else setSelected(null);
        },
      };
      const act = to[ev.key.toLowerCase()];
      if (!act) return;
      ev.preventDefault();
      act();
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  }, []);

  if (!ui.settings.dev.trim())
    return (
      <Say
        action={
          <Button size="sm" onClick={() => navigate("/app")}>
            Make the UI
          </Button>
        }
      >
        The app has no screens yet.
      </Say>
    );
  const failed = said(run.data?.heard.state ?? null, "failed");
  const missing = said(run.data?.heard.web ?? null, "missing");
  const inspects =
    mode === "edit" &&
    !locked &&
    !listing &&
    (!!picked || !(checking || panel === "theme"));
  const denied = !!data?.screens.length && data.screens.every((s) => !s.src);
  return (
    <div className="flex h-full flex-col">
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
            <Say>No screens are planned.</Say>
          ) : (
            <div className="relative flex min-h-0 grow" style={THEME}>
              <div className="relative flex min-w-0 grow">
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
                    {data.person
                      ? `${seer} may open none of these screens: each says why.`
                      : `Nobody with the role ${played} is in the seeds. View as someone else below, or seed a person with it.`}
                  </p>
                ) : null}
                <Board
                  ref={setBoard}
                  className="min-h-0 grow"
                  label={`The screens as ${seer}`}
                  tiles={tiles}
                  token={data.token}
                  size={data.size}
                  mode={mode}
                  locked={!locked ? null : panel === "theme" ? "clear" : "blur"}
                  pins={pins}
                  selected={selected}
                  onSelect={(key) => {
                    setSelected(key);
                    if (!key && mode === "use") setMode("edit");
                  }}
                  onView={(v) => BOARDS.set(eyes, v)}
                  onOutdated={() => setOutdated(true)}
                  onPin={() => setListing(true)}
                />
                {mode === "edit" ? (
                  <Tools of={editing} hidden={locked} />
                ) : null}
                {inspects && !open ? (
                  <Button
                    size="icon-sm"
                    variant="outline"
                    className="absolute top-2 right-2 z-10 bg-card"
                    aria-label="Show the element's panel"
                    title="Show the element's panel"
                    onClick={() => showElement(true)}
                  >
                    <PanelRightOpen />
                  </Button>
                ) : null}
                {locked ? (
                  <output className="absolute inset-x-0 top-3 z-10 mx-auto flex w-fit items-center gap-3 rounded-full border bg-card py-1.5 pr-1.5 pl-4 text-sm shadow-sm">
                    The agent is changing the app. You can edit again when it is
                    done.
                    <Button
                      size="sm"
                      variant="outline"
                      className="rounded-full"
                      onClick={() => agents.setPane(true)}
                    >
                      Show the agent
                    </Button>
                  </output>
                ) : null}
              </div>
              {listing ? (
                <Notes
                  notes={notes}
                  titles={Object.fromEntries(
                    tiles.map((t) => [t.key, t.title]),
                  )}
                  onClose={() => setListing(false)}
                  onShow={(n) => {
                    setSelected(n.screen);
                    board?.fit(n.screen);
                  }}
                />
              ) : inspects && open ? (
                <Panel of={editing} onHide={() => showElement(false)} />
              ) : null}
            </div>
          )}
        </div>
        {panel === "theme" && data ? (
          <ThemePanel ui={ui} of={editing} onClose={() => setPanel(null)} />
        ) : null}
        {checking ? (
          <Checks
            ui={ui}
            onShow={(id) => {
              if (!tiles.some((t) => t.key === id)) return;
              setSelected(id);
              board?.fit(id);
            }}
            onClose={() => setPanel(null)}
          />
        ) : null}
      </div>
      <div
        className="@container shrink-0 border-t bg-card px-3 py-2 text-sm"
        style={THEME}
      >
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 @5xl:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
          <div className="flex min-w-0 items-center gap-2">
            <span className="shrink-0 text-muted-foreground">View as</span>
            <Select value={eyes} onValueChange={choose}>
              <SelectTrigger size="sm" aria-label="View as">
                <SelectValue />
              </SelectTrigger>
              <SelectContent position="popper" align="start">
                <SelectGroup>
                  <SelectLabel>Role</SelectLabel>
                  {roles.map((r) => (
                    <SelectItem
                      key={r}
                      value={`${new URLSearchParams({ role: r })}`}
                    >
                      {r}
                    </SelectItem>
                  ))}
                </SelectGroup>
                {people.length ? (
                  <SelectGroup>
                    <SelectLabel>
                      {people.length > FEW
                        ? "Person · all are on Run"
                        : "Person"}
                    </SelectLabel>
                    {people
                      .filter((p, i) => i < FEW || p === someone)
                      .map((p) => (
                        <SelectItem
                          key={p.identifier}
                          value={`${new URLSearchParams({ person: p.identifier })}`}
                        >
                          {p.name}
                        </SelectItem>
                      ))}
                  </SelectGroup>
                ) : null}
              </SelectContent>
            </Select>
            {data?.person ? (
              <span className="truncate text-muted-foreground">
                {someone
                  ? data.person.roles.join(", ")
                  : `signed in as ${data.person.name}`}
              </span>
            ) : null}
          </div>
          <div className="col-span-2 row-start-2 min-w-0 justify-self-center @5xl:col-span-1 @5xl:col-start-2 @5xl:row-start-1">
            {editing.editor && board ? (
              <Bar
                editor={editing.editor}
                board={board}
                mode={mode}
                modes={MODES}
                onMode={setMode}
              />
            ) : null}
          </div>
          <div className="flex items-center gap-1 justify-self-end">
            <Find
              screens={tiles}
              selected={selected}
              onFind={(key) => {
                setSelected(key);
                board?.fit(key);
                board?.focus({ preventScroll: true });
              }}
            />
            <Button
              size="sm"
              variant={listing ? "secondary" : "ghost"}
              aria-pressed={listing}
              title="The notes for the agent (C)"
              onClick={() => setListing(!listing)}
            >
              <MessageSquare /> Notes
              {notes.some((n) => n.state !== "done")
                ? ` · ${notes.filter((n) => n.state !== "done").length}`
                : ""}
            </Button>
            <Button
              size="sm"
              variant={panel === "theme" ? "secondary" : "ghost"}
              aria-pressed={panel === "theme"}
              title="The colors, sizes and fonts of the whole app"
              onClick={() => setPanel(panel === "theme" ? null : "theme")}
            >
              <Palette /> Theme
            </Button>
            <Button
              size="sm"
              variant={checking ? "secondary" : "ghost"}
              aria-pressed={checking}
              title="What a browser finds of each screen"
              onClick={() => setPanel(checking ? null : "check")}
            >
              <ScanEye /> Check
              {wrong(ui).size ? ` · ${wrong(ui).size}` : ""}
            </Button>
          </div>
        </div>
      </div>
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
          Click an element on a screen, then Annotate, and write what should
          change.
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
