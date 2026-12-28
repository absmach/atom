import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Link, useNavigation } from "@atom/ui/navigation";
import { ChevronDown } from "lucide-react";
import { PATHS, type Tab } from "./next";
import type { Project } from "./project";

/** What a tab has beside the page it opens on, by its name in the address. */
const ADVANCED = {
  model: {
    all: "Every model",
    operations: "Operations",
    cedar: "Generated Cedar",
    sql: "Generated SQL",
  },
  data: {
    migrations: "Migrations",
    seeds: "Sample data",
    advice: "Index advice",
  },
  access: {
    roles: "Every role and field",
    proofs: "Proofs",
    tests: "Tests",
    changes: "Changes to accept",
    ask: "Playground",
  },
  app: {
    run: "Run, logs and services",
    check: "Browser check",
    look: "Look",
    release: "Before a release",
  },
} satisfies Record<Tab, Record<string, string>>;

/** What of a tab the address asks for; null is what the tab opens on. */
export const useView = () => useNavigation().search.get("view");

function has(name: string, project: Project) {
  // Only an app on Atom has callers of its own to ask as, and code.
  if (name === "ask" || name === "operations")
    return project.runtime === "atom";
  // What changes the project's files is not for another program's page.
  return (
    !project.embedded ||
    !["changes", ...Object.keys(ADVANCED.data)].includes(name)
  );
}

/** The way to all that a tab does not open on. */
export function Advanced({ tab, project }: { tab: Tab; project: Project }) {
  const views: Record<string, string> = ADVANCED[tab];
  const current = views[useView() ?? ""];
  const names = Object.keys(views).filter((name) => has(name, project));
  if (!names.length) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          size="sm"
          variant="ghost"
          aria-pressed={!!current}
          className="text-muted-foreground aria-pressed:bg-tint aria-pressed:text-link"
        >
          {current ?? "Advanced"} <ChevronDown />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {names.map((name) => (
          <DropdownMenuItem key={name} asChild>
            <Link href={`${PATHS[tab]}?view=${name}`}>{views[name]}</Link>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
