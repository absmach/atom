import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Link, useNavigation } from "@atom/ui/navigation";
import { BookOpen, Moon, SquareTerminal, Sun } from "lucide-react";
import { useTheme } from "next-themes";
import * as React from "react";
import { useAgents } from "./agent-context";
import { useKeepDrafts } from "./design/drafts";
import { Embedded } from "./embedded";
import { Mark } from "./mark";
import { Dot, type Next, NextLine, PATHS, type Tab, useNext } from "./next";
import { type Project, useNews, useProject } from "./project";
import { ProjectMenu } from "./projects";
import { RunButton } from "./run-button";
import { endSplash, PLACE } from "./splash";
import { Advanced } from "./views";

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
const ModelTab = lazily(() =>
  import("./design/design").then((m) => m.ModelTab),
);
const AppTab = lazily(() => import("./app").then((m) => m.AppTab));
const RunTab = lazily(() => import("./run").then((m) => m.RunTab));
const Guide = lazily(() => import("./guide").then((m) => m.Guide));
const NewApp = lazily(() => import("./new-app").then((m) => m.NewApp));
const AgentPane = lazily(() => import("./agents").then((m) => m.AgentPane));
const Update = lazily(() => import("./update").then((m) => m.Update));

const TABS: {
  tab: Tab;
  label: string;
  Page: React.ComponentType<{ project: Project }> & {
    preload: () => Promise<unknown>;
  };
}[] = [
  { tab: "model", label: "Model", Page: ModelTab },
  { tab: "data", label: "Data", Page: DataTab },
  { tab: "access", label: "Access", Page: AccessTab },
  { tab: "app", label: "App", Page: AppTab },
  { tab: "run", label: "Run", Page: RunTab },
];
/** What there is of Studio in another program's page. */
const EMBEDDED = TABS.filter((t) => t.tab !== "app" && t.tab !== "run");
/** What there is of Studio in a folder without an app: the way back from the
 * guide too, which a window of its own has no other button for. */
const NEW: typeof TABS = [{ tab: "model", label: "New app", Page: NewApp }];

/** The tab Studio opens on, loaded: Studio is shown once it is, so that the
 * tab is never first shown empty and then revealed only by React's throttle. */
export const opening = () =>
  (
    TABS.find((t) => PATHS[t.tab] === location.pathname) ?? TABS[0]
  ).Page.preload();
const GUIDE = "/guide";

/** The other tabs and the agents' pane, loaded once Studio is shown and has
 * nothing to do, so that going to one does not wait for it. */
function preloadTheRest(embedded: boolean) {
  const all = () => {
    for (const t of embedded ? EMBEDDED : TABS)
      t.Page.preload().catch(() => {});
    if (!embedded) AgentPane.preload().catch(() => {});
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
  const { agents, pane, setPane } = useAgents();
  const embedded = project?.embedded;
  const { data: next } = useNext(embedded === false);
  const guide = pathname === GUIDE && !embedded;
  React.useEffect(() => {
    // Loading them would hold up the splash.
    if (embedded !== undefined)
      endSplash().then(() => preloadTheRest(embedded));
  }, [embedded]);
  React.useEffect(() => {
    if (error) endSplash();
  }, [error]);
  const help = React.useEffectEvent((e: KeyboardEvent) => {
    if (e.key !== "F1" || embedded) return;
    e.preventDefault();
    navigate(GUIDE);
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    const hear = (e: KeyboardEvent) => help(e);
    addEventListener("keydown", hear);
    return () => removeEventListener("keydown", hear);
  }, []);
  const tabs = embedded ? EMBEDDED : project?.empty ? NEW : TABS;
  const { tab, Page } = tabs.find((t) => PATHS[t.tab] === pathname) ?? tabs[0];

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
  if (embedded) {
    return (
      <Embedded value={true}>
        <div className="flex h-full flex-col">
          <header className="flex h-11 shrink-0 items-center border-b bg-card px-2">
            <Tabs tabs={tabs} current={tab} />
            <div className="ml-auto flex items-center gap-1">
              <Advanced tab={tab} project={project} />
              {connected ? null : <NotConnected />}
              <ThemeButton />
            </div>
          </header>
          <main className="min-h-0 grow overflow-auto">
            <React.Suspense fallback={null}>
              <div key={tab} className="h-full animate-arrive">
                <Page project={project} />
              </div>
            </React.Suspense>
          </main>
        </div>
      </Embedded>
    );
  }
  return (
    <div className="flex h-full flex-col">
      <header className="flex h-12 shrink-0 items-center gap-1 border-b bg-card px-3">
        <Mark id={PLACE} className="mr-1" />
        <ProjectMenu project={project} />
        <Tabs
          tabs={tabs}
          current={guide ? null : tab}
          tones={project.empty ? undefined : next?.tones}
          className="ml-3"
        />
        <div className="ml-auto flex items-center gap-1">
          {guide || project.empty ? null : (
            <Advanced tab={tab} project={project} />
          )}
          <React.Suspense fallback={null}>
            <Update />
          </React.Suspense>
          {connected ? null : <NotConnected />}
          {project.empty ? null : <RunButton project={project} />}
          <Button
            size="sm"
            variant="ghost"
            aria-pressed={pane}
            className="aria-pressed:bg-tint aria-pressed:text-link"
            onClick={() => setPane(!pane)}
          >
            <SquareTerminal /> Agents
            {agents === "none" ? null : (
              <span
                role="img"
                aria-label={agents === "working" ? "At work" : "Waits for you"}
                className={cn(
                  "size-2 rounded-full bg-amber-500",
                  agents === "working" && "animate-pulse",
                )}
              />
            )}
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
            <div
              key={guide ? GUIDE : project.empty ? "new" : tab}
              className="h-full animate-arrive"
            >
              {guide ? <Guide /> : <Page project={project} />}
            </div>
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

function Tabs({
  tabs,
  current,
  tones,
  className,
}: {
  tabs: typeof TABS;
  current: Tab | null;
  /** How each stands. */
  tones?: Next["tones"];
  className?: string;
}) {
  return (
    <nav aria-label="Studio" className={cn("flex h-full", className)}>
      {tabs.map((t) => (
        <Link
          key={t.tab}
          href={PATHS[t.tab]}
          aria-current={t.tab === current ? "page" : undefined}
          className="relative flex items-center px-3 text-sm font-medium text-muted-foreground -outline-offset-2 transition-colors after:absolute after:inset-x-2 after:bottom-0 after:h-0.5 after:scale-x-0 after:rounded-full after:bg-link after:transition-transform hover:text-foreground aria-[current=page]:text-link aria-[current=page]:after:scale-x-100"
        >
          {t.label}
          <Dot tone={tones?.[t.tab]} />
        </Link>
      ))}
    </nav>
  );
}

function NotConnected() {
  return (
    <output className="px-2 text-xs text-destructive">Not connected</output>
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
