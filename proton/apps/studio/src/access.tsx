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
import type * as React from "react";
import { Changes } from "./access-changes";
import { Proofs, Roles } from "./access-rules";
import { Tests } from "./access-tests";
import { Who } from "./access-who";
import { ProjectDatabase } from "./data";
import { useEmbedded } from "./embedded";
import type { Project } from "./project";
import { ask } from "./server";
import { useView } from "./views";
import { useWork } from "./work";

const VIEWS: Record<string, React.ComponentType<{ project: Project }>> = {
  roles: Roles,
  proofs: Proofs,
  tests: Tests,
  changes: Changes,
  ask: Playground,
};

/** Who may do what, in words, and all that proves it. */
export function AccessTab({ project }: { project: Project }) {
  const View = VIEWS[useView() ?? ""] ?? Who;
  return (
    <div className="p-5">
      <View project={project} />
    </div>
  );
}

function Playground({ project }: { project: Project }) {
  const embedded = useEmbedded();
  return (
    <ProjectDatabase project={project}>
      {() => (
        <AccessPage
          tools={
            embedded
              ? undefined
              : (asked, access) => <SaveTest asked={asked} access={access} />
          }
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
