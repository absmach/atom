import { Button } from "@atom/ui/button";
import { useNavigation } from "@atom/ui/navigation";
import { Pane } from "@atom/ui/pane";
import { useQuery } from "@tanstack/react-query";
import { FileCode, Plus } from "lucide-react";
import * as React from "react";
import { useEmbedded } from "../embedded";
import type { Problem, Project } from "../project";
import { ask } from "../server";
import { keepView, view } from "../view";
import { useView } from "../views";
import { GeneratedCedar, GeneratedSql } from "./generated";
import { Graph } from "./graph";
import type { Design } from "./model";
import { Card, ModelCard, Part } from "./model-card";
import { NewModel } from "./model-edit";
import { Operations } from "./operations";
import { type Goal, Source } from "./source";

type ViewProps = {
  project: Project;
  onShow: (model: string) => void;
  /** Opens the code at a place. */
  onOpen: (goal: Goal) => void;
  /** Opens and closes the code. */
  code?: React.ReactNode;
};

const VIEWS: Record<string, React.ComponentType<ViewProps>> = {
  operations: Operations,
  cedar: GeneratedCedar,
  sql: GeneratedSql,
};

/** What is wrong with the types of the app's code. */
function useTypes(enabled: boolean) {
  const { data } = useQuery({
    queryKey: ["rules", "types"],
    queryFn: ({ signal }) => ask<Problem[]>("/types", { signal }),
    enabled,
  });
  return data ?? [];
}

/** The models of the app, and the files that say them. */
export function ModelTab({ project }: { project: Project }) {
  const View = VIEWS[useView() ?? ""] ?? Models;
  // Closed until asked for, or where something in it is to be mended.
  const [kept, setKept] = React.useState(() => view().source);
  // Another program's page asks nothing of the programs here.
  const types = useTypes(!project.embedded);
  const problems = [...(project.diagnostics ?? []), ...types];
  const open = kept ?? problems.length > 0;
  const showSource = (source: boolean) => {
    keepView({ source });
    setKept(source);
  };
  const [goal, setGoal] = React.useState<Goal | null>(null);
  const show = React.useCallback(
    (model: string) => setGoal({ file: null, path: model }),
    [],
  );
  return (
    <div className="flex h-full">
      <div className="flex min-w-0 grow flex-col">
        <View
          project={project}
          onShow={show}
          onOpen={(goal) => {
            setGoal(goal);
            showSource(true);
          }}
          code={
            <Button
              size="sm"
              variant="ghost"
              aria-pressed={open}
              className="aria-pressed:bg-tint aria-pressed:text-link"
              onClick={() => showSource(!open)}
            >
              <FileCode /> Code
            </Button>
          }
        />
      </div>
      {open ? (
        <Pane
          name="source"
          label="Code"
          side="right"
          width={520}
          least={320}
          onHide={() => showSource(false)}
        >
          <Source project={project} problems={problems} goal={goal} />
        </Pane>
      ) : null}
    </div>
  );
}

/** The models, and how they relate. */
function Models({ project, onShow, code }: ViewProps) {
  const { navigate } = useNavigation();
  const all = useView() === "all";
  const [selected, setSelected] = React.useState<string | null>(null);
  const { data, error } = useQuery({
    queryKey: ["design", all],
    queryFn: ({ signal }) => ask<Design>(`/design?all=${all}`, { signal }),
    placeholderData: (before) => before,
  });
  function select(name: string | null) {
    setSelected(name);
    if (name) onShow(name);
  }
  const model = selected ? data?.models[selected] : undefined;
  if (!data) {
    return error ? (
      <p className="p-6 text-sm text-destructive">{error.message}</p>
    ) : null;
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: Escape closes the card
    <div
      className="min-h-0 grow"
      onKeyDown={(e) => {
        if (e.key === "Escape" && !e.defaultPrevented) setSelected(null);
      }}
    >
      <Graph
        design={data}
        all={all}
        onAll={() => navigate("/?view=all")}
        tools={code}
        selected={model ? selected : null}
        onSelect={select}
      >
        {project.schema ? null : (
          <output className="absolute bottom-12 left-2 rounded-md bg-destructive px-2 py-1 text-sm text-white">
            The sources do not compile. This is the last model that did.
          </output>
        )}
        {model ? (
          <ModelCard design={data} model={model} onSelect={select} />
        ) : (
          <Summary design={data} onSelect={select} />
        )}
      </Graph>
    </div>
  );
}

/** The roles, and a new model: until it is wanted a button, for the diagram
 * has the room. */
function Summary({
  design,
  onSelect,
}: {
  design: Design;
  onSelect: (name: string) => void;
}) {
  const embedded = useEmbedded();
  const count = design.layout.nodes.length;
  const [open, setOpen] = React.useState(() => view().overview ?? count === 0);
  const show = (overview: boolean) => {
    keepView({ overview });
    setOpen(overview);
  };
  const title = embedded ? "Roles" : "New model";
  if (!open)
    return (
      <Button
        size="sm"
        variant="outline"
        className="absolute top-2 right-2 h-10 bg-popover"
        aria-expanded={false}
        onClick={() => show(true)}
      >
        {embedded ? null : <Plus />} {title}
      </Button>
    );
  const includes = Object.entries(design.role_includes);
  return (
    <Card
      title={title}
      about="Click a model in the diagram to see and change it."
      onClose={() => show(false)}
    >
      {embedded ? null : <NewModel onMade={onSelect} />}
      <Part title="Roles">
        <p>{design.roles.join(", ") || "None"}</p>
        {includes.map(([role, others]) => (
          <p key={role} className="text-muted-foreground">
            {role} is also {others.join(", ")}
          </p>
        ))}
      </Part>
    </Card>
  );
}
