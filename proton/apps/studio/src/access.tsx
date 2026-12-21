import { AccessPage, type Asked } from "@atom/access";
import type { Access } from "@atom/access/access";
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Link, useNavigation } from "@atom/ui/navigation";
import { FlaskConical } from "lucide-react";
import { Proofs, Roles } from "./access-rules";
import { Tests } from "./access-tests";
import { ProjectDatabase, useWork } from "./data";
import type { Project } from "./project";
import { ask } from "./server";

const VIEWS = {
  ask: { label: "Playground", View: Playground },
  roles: { label: "Roles", View: Roles },
  proofs: { label: "Proofs", View: Proofs },
  tests: { label: "Tests", View: Tests },
};

/** Who may do what: asked, listed, proved and tested. */
export function AccessTab({ project }: { project: Project }) {
  const { search } = useNavigation();
  const { View } = VIEWS[search.get("view") as "ask"] ?? VIEWS.ask;
  return (
    <div className="grid gap-5 p-5">
      <nav aria-label="Access" className="flex flex-wrap gap-1">
        {Object.entries(VIEWS).map(([name, v]) => (
          <Link
            key={name}
            href={name === "ask" ? "/access" : `/access?view=${name}`}
            aria-current={v.View === View ? "page" : undefined}
            className="rounded-md px-3 py-1.5 text-sm font-medium text-muted-foreground hover:bg-muted aria-[current=page]:bg-tint aria-[current=page]:text-link"
          >
            {v.label}
          </Link>
        ))}
      </nav>
      <View project={project} />
    </div>
  );
}

function Playground({ project }: { project: Project }) {
  if (project.runtime !== "atom")
    return (
      <p className="text-sm text-muted-foreground">
        Only an app on Atom has callers of its own to ask as. Tests answer for
        any app.
      </p>
    );
  return (
    <ProjectDatabase project={project}>
      {() => (
        <AccessPage
          tools={(asked, access) => <SaveTest asked={asked} access={access} />}
        />
      )}
    </ProjectDatabase>
  );
}

/** Keeps one of the answers as a test. */
function SaveTest({ asked, access }: { asked: Asked; access: Access }) {
  const save = useWork(
    (a: { action: string; allowed: boolean }) =>
      ask("/tests/case", {
        body: {
          caller: asked.seen.caller.id,
          tenant: asked.seen.tenant?.id ?? null,
          model: asked.model,
          id: asked.id,
          action: a.action,
          expect: a.allowed,
        },
      }),
    () => "Kept in access.tests.toml",
  );
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="sm" variant="outline" disabled={save.isPending}>
          <FlaskConical /> Save as a test
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {access.actions.map((a) => (
          <DropdownMenuItem key={a.action} onClick={() => save.mutate(a)}>
            {a.allowed ? "May" : "May not"} {a.action}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
