import { useQuery } from "@tanstack/react-query";
import * as React from "react";
import type { Project } from "../project";
import { ask } from "../server";
import { Graph, type Show } from "./graph";
import type { Design } from "./model";
import { Card, ModelCard, Part } from "./model-card";

/** The models and rules of the app, and how they relate. */
export function DesignTab({ project }: { project: Project }) {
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
  const model = selected ? data?.models[selected] : undefined;
  if (!data) {
    return error ? (
      <p className="p-6 text-sm text-destructive">{error.message}</p>
    ) : null;
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: Escape closes the card
    <div
      className="flex h-full"
      onKeyDown={(e) => {
        if (e.key === "Escape" && !e.defaultPrevented) setSelected(null);
      }}
    >
      <Graph
        design={data}
        show={show}
        onShow={setShow}
        selected={model ? selected : null}
        onSelect={setSelected}
      >
        {project.schema ? null : (
          <output className="absolute bottom-12 left-2 rounded-md bg-destructive px-2 py-1 text-sm text-white">
            The sources do not compile. This is the last model that did.
          </output>
        )}
        {model ? (
          <ModelCard design={data} model={model} onSelect={setSelected} />
        ) : (
          <Summary design={data} />
        )}
      </Graph>
    </div>
  );
}

function Summary({ design }: { design: Design }) {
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
    </Card>
  );
}
