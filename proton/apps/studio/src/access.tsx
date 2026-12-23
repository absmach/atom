import { AccessPage, type Asked } from "@atom/access";
import type { Access } from "@atom/access/access";
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { FlaskConical } from "lucide-react";
import { Changes } from "./access-changes";
import { Proofs, Roles } from "./access-rules";
import { Tests } from "./access-tests";
import { ProjectDatabase } from "./data";
import type { Project } from "./project";
import { ask } from "./server";
import { useView, Views } from "./views";
import { useWork } from "./work";

const VIEWS = {
  ask: { label: "Playground", View: Playground },
  roles: { label: "Roles", View: Roles },
  proofs: { label: "Proofs", View: Proofs },
  tests: { label: "Tests", View: Tests },
  changes: { label: "Changes", View: Changes },
};

/** Who may do what: asked, listed, proved, tested, and what changed. */
export function AccessTab({ project }: { project: Project }) {
  const { View } = useView(VIEWS);
  return (
    <div className="grid gap-5 p-5">
      <Views label="Access" path="/access" views={VIEWS} />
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
