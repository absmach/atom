import { useQuery } from "@tanstack/react-query";
import type { Project } from "./project";
import { BeforeRelease } from "./release";
import { Running } from "./run";
import { ask } from "./server";
import { Canvas } from "./ui/canvas";
import { Look } from "./ui/look";
import { built, type Ui } from "./ui/ui";
import { useView } from "./views";

/** The app itself: its screens, live, and all about having them made and
 * running them. */
export function AppTab({ project }: { project: Project }) {
  const view = useView();
  if (view === "run" || (!view && project.skips_ui))
    return <Running project={project} />;
  if (view === "release")
    return (
      <div className="mx-auto max-w-4xl p-6">
        <BeforeRelease />
      </div>
    );
  return <Screens look={view === "look"} opened={!view} />;
}

function Screens({
  look,
  opened,
}: {
  look: boolean;
  /** Nothing of it was asked for by name. */
  opened: boolean;
}) {
  const { data, error } = useQuery({
    queryKey: ["ui"],
    queryFn: ({ signal }) => ask<Ui>("/ui", { signal }),
  });
  if (error)
    return (
      <p role="alert" className="p-6 text-sm text-destructive">
        {error.message}
      </p>
    );
  if (!data)
    return (
      <p className="p-6 text-sm text-muted-foreground">
        Checking the access rules…
      </p>
    );
  // Until there are screens, what they should be like is asked for.
  if (look || (opened && !built(data))) return <Look ui={data} />;
  return <Canvas ui={data} />;
}
