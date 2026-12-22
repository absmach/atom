import { Button } from "@atom/ui/button";
import { Pane } from "@atom/ui/pane";
import { useQuery } from "@tanstack/react-query";
import { FileCode } from "lucide-react";
import * as React from "react";
import type { Project } from "../project";
import { ask } from "../server";
import { useView, Views } from "../views";
import { GeneratedCedar, GeneratedSql } from "./generated";
import { Graph, type Show } from "./graph";
import type { Design } from "./model";
import { Card, ModelCard, Part } from "./model-card";
import { NewModel } from "./model-edit";
import { type Goal, Source } from "./source";

const SOURCE = "proton-source";
const VIEWS = {
  model: { label: "Model", View: ModelView },
  cedar: {
    label: "Cedar",
    title: "The Cedar Proton makes",
    View: GeneratedCedar,
  },
  sql: { label: "SQL", title: "The SQL Proton makes", View: GeneratedSql },
};

type ViewProps = { project: Project; onShow: (model: string) => void };

/** The models and rules of the app, and the files that say them. */
export function DesignTab({ project }: { project: Project }) {
  const { View } = useView(VIEWS);
  const [open, setOpen] = React.useState(
    () => localStorage.getItem(SOURCE) !== "closed",
  );
  const [goal, setGoal] = React.useState<Goal | null>(null);
  const show = React.useCallback(
    (model: string) => setGoal({ file: null, path: model }),
    [],
  );
  return (
    <div className="flex h-full">
      <div className="flex min-w-0 grow flex-col">
        <div className="flex items-center justify-between gap-2 border-b bg-card px-3 py-1.5">
          <Views label="Design" path="/" views={VIEWS} />
          <Button
            size="sm"
            variant="ghost"
            aria-pressed={open}
            className="shrink-0 aria-pressed:bg-tint aria-pressed:text-link"
            onClick={() => {
              localStorage.setItem(SOURCE, open ? "closed" : "open");
              setOpen(!open);
            }}
          >
            <FileCode /> Source
          </Button>
        </div>
        <div className="flex min-h-0 grow flex-col">
          <View project={project} onShow={show} />
        </div>
      </div>
      {open ? (
        <Pane name="source" label="Source" side="right" width={520} least={320}>
          <Source project={project} goal={goal} />
        </Pane>
      ) : null}
    </div>
  );
}

/** The models, and how they relate. */
function ModelView({ project, onShow }: ViewProps) {
  const [show, setShow] = React.useState<Show>({
    built_in: false,
    generated: false,
  });
  const [selected, setSelected] = React.useState<string | null>(null);
  const { data, error } = useQuery({
    queryKey: ["design", show],
    queryFn: ({ signal }) =>
      ask<Design>(
        `/design?built_in=${show.built_in}&generated=${show.generated}`,
        { signal },
      ),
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
        show={show}
        onShow={setShow}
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

function Summary({
  design,
  onSelect,
}: {
  design: Design;
  onSelect: (name: string) => void;
}) {
  const includes = Object.entries(design.role_includes);
  return (
    <Card
      title={`${design.layout.nodes.length} models`}
      about="Open one to see its fields and rules."
    >
      <Part title="Roles">
        <p>{design.roles.join(", ") || "None"}</p>
        {includes.map(([role, others]) => (
          <p key={role} className="text-muted-foreground">
            {role} is also {others.join(", ")}
          </p>
        ))}
      </Part>
      <Part title="New model">
        <NewModel onMade={onSelect} />
      </Part>
    </Card>
  );
}
