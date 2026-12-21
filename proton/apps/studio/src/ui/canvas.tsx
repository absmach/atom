import type { AtomCanvas } from "@atom/canvas";
import { Canvas as Board, type Mode, type Tile } from "@atom/canvas/react";
import { Button } from "@atom/ui/button";
import { useQuery } from "@tanstack/react-query";
import { Hand, Maximize, MousePointer2, ZoomIn, ZoomOut } from "lucide-react";
import * as React from "react";
import { ask, send } from "../server";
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
        <Board
          ref={board}
          className="min-h-0 grow"
          label={`The screens as ${chosen}`}
          tiles={tiles}
          token={data.token}
          size={data.size}
          mode={mode}
          pins={[]}
          selected={selected}
          onSelect={setSelected}
        />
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
