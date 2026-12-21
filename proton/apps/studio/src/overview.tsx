import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { PageHeader } from "@atom/ui/page-header";
import type { Project } from "./project";

export function Overview({ project }: { project: Project }) {
  const problems = project.diagnostics ?? [];
  const models = Object.values(project.schema?.models ?? {}).filter(
    (m) => m.origin === "project",
  );
  return (
    <div className="mx-auto grid max-w-4xl gap-6 p-6">
      <PageHeader title={project.name} description={project.dir} />
      {project.error ? (
        <Alert variant="destructive">
          <AlertTitle>The project cannot be read</AlertTitle>
          <AlertDescription>{project.error}</AlertDescription>
        </Alert>
      ) : null}
      {project.empty ? (
        <Alert>
          <AlertTitle>There is no app here yet</AlertTitle>
          <AlertDescription>
            An app begins with its model, in schema/app.cedarschema.
          </AlertDescription>
        </Alert>
      ) : null}
      {problems.length > 0 ? (
        <Facts title={`Problems · ${problems.length}`}>
          {problems.map((p, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: two may be the same
            <li key={i} className="grid gap-0.5 px-4 py-3">
              <span className="text-xs text-muted-foreground">
                {[p.file, p.path].filter(Boolean).join(" · ")}
              </span>
              <span>{p.message}</span>
              {p.help ? (
                <span className="text-muted-foreground">{p.help}</span>
              ) : null}
            </li>
          ))}
        </Facts>
      ) : null}
      {models.length > 0 ? (
        <Facts title={`Models · ${models.length}`}>
          {models.map((m) => (
            <li key={m.name} className="flex justify-between gap-3 px-4 py-2">
              <span className="font-medium">{m.name}</span>
              <code className="text-muted-foreground">{m.table}</code>
            </li>
          ))}
        </Facts>
      ) : null}
      {project.inputs.length > 0 ? (
        <Facts title="Files">
          {project.inputs.map((f) => (
            <li key={f.name} className="flex justify-between gap-3 px-4 py-2">
              <code>{f.name}</code>
              <span className="text-muted-foreground">{f.label}</span>
            </li>
          ))}
        </Facts>
      ) : null}
    </div>
  );
}

function Facts({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid gap-2">
      <h2 className="text-sm font-semibold">{title}</h2>
      <ul className="divide-y rounded-lg border bg-card text-sm">{children}</ul>
    </section>
  );
}
