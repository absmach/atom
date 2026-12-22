import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Link, useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import {
  BookOpen,
  ChevronDown,
  FolderOpen,
  Moon,
  SquareTerminal,
  Sun,
} from "lucide-react";
import { useTheme } from "next-themes";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { useKeepDrafts } from "./design/drafts";
import { Dot, NextLine, PATHS, type Tab, useNext } from "./next";
import { type Project, useNews, useProject } from "./project";
import { ask } from "./server";

/** A part of Studio that loads when first shown, or when `preload` asks.
 * Once loaded it renders at once. React.lazy suspends on its first render
 * even then, and React shows what suspended at most every 300 ms, which on
 * opening Studio cost two such waits. */
function lazily<P extends object>(load: () => Promise<React.ComponentType<P>>) {
  let loaded: React.ComponentType<P> | null = null;
  let loading: Promise<React.ComponentType<P>> | null = null;
  const preload = () => {
    loading ??= load().then((c) => {
      loaded = c;
      return c;
    });
    return loading;
  };
  function Lazy(props: P) {
    const Shown = loaded ?? React.use(preload());
    return <Shown {...props} />;
  }
  return Object.assign(Lazy, { preload });
}
const AccessTab = lazily(() => import("./access").then((m) => m.AccessTab));
const DataTab = lazily(() => import("./data").then((m) => m.DataTab));
const DesignTab = lazily(() =>
  import("./design/design").then((m) => m.DesignTab),
);
const RunTab = lazily(() => import("./run").then((m) => m.RunTab));
const UiTab = lazily(() => import("./ui/ui").then((m) => m.UiTab));
const Guide = lazily(() => import("./guide").then((m) => m.Guide));
const NewApp = lazily(() => import("./new-app").then((m) => m.NewApp));
const AgentPane = lazily(() => import("./agents").then((m) => m.AgentPane));

const TABS: {
  tab: Tab;
  label: string;
  Page: React.ComponentType<{ project: Project }> & {
    preload: () => Promise<unknown>;
  };
}[] = [
  { tab: "design", label: "Design", Page: DesignTab },
  { tab: "data", label: "Data", Page: DataTab },
  { tab: "access", label: "Access", Page: AccessTab },
  { tab: "ui", label: "UI", Page: UiTab },
  { tab: "run", label: "Run", Page: RunTab },
];

/** The tab Studio opens on, loaded: Studio is shown once it is, so that the
 * tab is never first shown empty and then revealed only by React's throttle. */
export const opening = () =>
  (
    TABS.find((t) => PATHS[t.tab] === location.pathname) ?? TABS[0]
  ).Page.preload();
const GUIDE = "/guide";

/** The other tabs and the agents' pane, loaded once Studio is shown and has
 * nothing to do, so that going to one does not wait for it. */
function preloadTheRest() {
  const all = () => {
    for (const t of TABS) t.Page.preload().catch(() => {});
    AgentPane.preload().catch(() => {});
  };
  if ("requestIdleCallback" in window)
    requestIdleCallback(all, { timeout: 3000 });
  else setTimeout(all, 1000);
}

export function Shell() {
  const connected = useNews();
  useKeepDrafts();
  const { data: project, error } = useProject();
  const { pathname, navigate } = useNavigation();
  const { pane, setPane } = useAgents();
  const { data: next } = useNext();
  const guide = pathname === GUIDE;
  React.useEffect(preloadTheRest, []);
  const help = React.useEffectEvent((e: KeyboardEvent) => {
    if (e.key !== "F1") return;
    e.preventDefault();
    navigate(GUIDE);
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    const hear = (e: KeyboardEvent) => help(e);
    addEventListener("keydown", hear);
    return () => removeEventListener("keydown", hear);
  }, []);
  const { tab, Page } = TABS.find((t) => PATHS[t.tab] === pathname) ?? TABS[0];

  if (!project) {
    return error ? (
      <div className="mx-auto max-w-lg p-8">
        <Alert variant="destructive">
          <AlertTitle>The project cannot be shown</AlertTitle>
          <AlertDescription>{error.message}</AlertDescription>
        </Alert>
      </div>
    ) : null;
  }
  return (
    <div className="flex h-full flex-col">
      <header className="flex h-12 shrink-0 items-center gap-1 border-b bg-card px-3">
        <img src="/atom-studio.svg" alt="" className="mr-1 size-6" />
        <ProjectMenu project={project} />
        <nav aria-label="Studio" className="ml-3 flex h-full">
          {TABS.map((t) => (
            <Link
              key={t.tab}
              href={PATHS[t.tab]}
              aria-current={t.tab === tab && !guide ? "page" : undefined}
              className="flex items-center border-b-2 border-transparent px-3 text-sm font-medium text-muted-foreground -outline-offset-2 hover:text-foreground aria-[current=page]:border-link aria-[current=page]:text-link"
            >
              {t.label}
              <Dot tone={project.empty ? undefined : next?.tones[t.tab]} />
            </Link>
          ))}
        </nav>
        <div className="ml-auto flex items-center gap-1">
          {connected ? null : (
            <output className="px-2 text-xs text-destructive">
              Not connected
            </output>
          )}
          <Button
            size="sm"
            variant="ghost"
            aria-pressed={pane}
            className="aria-pressed:bg-tint aria-pressed:text-link"
            onClick={() => setPane(!pane)}
          >
            <SquareTerminal /> Agents
          </Button>
          <Button size="icon" variant="ghost" asChild>
            <Link href={GUIDE} aria-label="Guide" title="Guide (F1)">
              <BookOpen />
            </Link>
          </Button>
          <ThemeButton />
        </div>
      </header>
      <NextLine project={project} />
      <div className="flex min-h-0 grow">
        <main className="min-w-0 grow overflow-auto">
          <React.Suspense fallback={null}>
            {guide ? (
              <Guide />
            ) : tab === "design" && project.empty ? (
              <NewApp />
            ) : (
              <Page project={project} />
            )}
          </React.Suspense>
        </main>
        {pane ? (
          <React.Suspense fallback={null}>
            <AgentPane />
          </React.Suspense>
        ) : null}
      </div>
    </div>
  );
}

function ProjectMenu({ project }: { project: Project }) {
  const { data } = useQuery({
    queryKey: ["projects"],
    queryFn: () =>
      ask<{ windows: boolean; recent: { dir: string; label: string }[] }>(
        "/projects",
      ),
  });
  const open = (dir?: string) =>
    ask("/projects", { body: { dir } }).catch((e) => toast.error(e.message));

  // A page in a browser has no other windows to open.
  if (!data?.windows) {
    return (
      <span className="font-semibold" title={project.dir}>
        {project.name}
      </span>
    );
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" title={project.dir} className="font-semibold">
          {project.name} <ChevronDown />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-72">
        {data.recent.length > 0 ? (
          <>
            <DropdownMenuLabel>Opened lately</DropdownMenuLabel>
            {data.recent.map((r) => (
              <DropdownMenuItem key={r.dir} onClick={() => open(r.dir)}>
                {r.label}
              </DropdownMenuItem>
            ))}
            <DropdownMenuSeparator />
          </>
        ) : null}
        <DropdownMenuItem onClick={() => open()}>
          <FolderOpen /> Open a folder…
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function ThemeButton() {
  const { resolvedTheme, setTheme } = useTheme();
  const dark = resolvedTheme === "dark";
  return (
    <Button
      size="icon"
      variant="ghost"
      aria-label={dark ? "Use the light theme" : "Use the dark theme"}
      onClick={() => setTheme(dark ? "light" : "dark")}
    >
      {dark ? <Sun /> : <Moon />}
    </Button>
  );
}
