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
  ChevronDown,
  FolderOpen,
  Moon,
  SquareTerminal,
  Sun,
} from "lucide-react";
import { useTheme } from "next-themes";
import * as React from "react";
import { toast } from "sonner";
import { AccessTab } from "./access";
import { AgentPane } from "./agents";
import { DataTab } from "./data";
import { DesignTab } from "./design/design";
import { useKeepDrafts } from "./design/drafts";
import { type Project, useNews, useProject } from "./project";
import { RunTab } from "./run";
import { ask } from "./server";

const TABS = [
  { path: "/", label: "Design", Page: DesignTab },
  { path: "/data", label: "Data", Page: DataTab },
  { path: "/access", label: "Access", Page: AccessTab },
  { path: "/run", label: "Run", Page: RunTab },
];

export function Shell() {
  const connected = useNews();
  useKeepDrafts();
  const { data: project, error } = useProject();
  const { pathname } = useNavigation();
  const [agents, setAgents] = React.useState(false);
  const { Page } = TABS.find((t) => t.path === pathname) ?? TABS[0];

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
        <img src="/proton.svg" alt="" className="mr-1 size-6" />
        <ProjectMenu project={project} />
        <nav aria-label="Studio" className="ml-3 flex h-full">
          {TABS.map((t) => (
            <Link
              key={t.path}
              href={t.path}
              aria-current={t.Page === Page ? "page" : undefined}
              className="flex items-center border-b-2 border-transparent px-3 text-sm font-medium text-muted-foreground hover:text-foreground aria-[current=page]:border-link aria-[current=page]:text-link"
            >
              {t.label}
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
            aria-pressed={agents}
            className="aria-pressed:bg-tint aria-pressed:text-link"
            onClick={() => setAgents(!agents)}
          >
            <SquareTerminal /> Agents
          </Button>
          <ThemeButton />
        </div>
      </header>
      <div className="flex min-h-0 grow">
        <main className="min-w-0 grow overflow-auto">
          <Page project={project} />
        </main>
        {agents ? <AgentPane /> : null}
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
