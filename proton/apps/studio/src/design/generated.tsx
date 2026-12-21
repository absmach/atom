import { Button } from "@atom/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useQuery } from "@tanstack/react-query";
import { Copy } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import type { Project } from "../project";
import { ask } from "../server";
import { CodeView } from "./code";

const BROKEN = (
  <p className="p-5 text-sm text-destructive">
    The sources do not compile. See the problems under the source.
  </p>
);

/** The whole schema and policies, with what Proton adds to the project's. */
export function GeneratedCedar({ project }: { project: Project }) {
  const cedar = project.schema?.cedar;
  if (!cedar) return BROKEN;
  return (
    <CodeView
      name="The effective Cedar"
      text={`${cedar.schema.trim()}\n\n// Policies\n\n${cedar.policies.trim()}\n`}
    />
  );
}

type Filter = { model: string; target: string; sql: string; sample: string };
const ANYONE = "-";

/** The SQL that the rules become. */
export function GeneratedSql({ project }: { project: Project }) {
  const [role, setRole] = React.useState(ANYONE);
  const [chosen, setChosen] = React.useState<string | null>(null);
  const { data, error } = useQuery({
    queryKey: ["data", role],
    queryFn: ({ signal }) =>
      ask<{ filters: Filter[] }>(
        role === ANYONE ? "/data" : `/data?role=${encodeURIComponent(role)}`,
        { signal },
      ),
    placeholderData: (before) => before,
  });
  if (!project.schema) return BROKEN;
  const models = [...new Set(data?.filters.map((f) => f.model))];
  const model = models.find((m) => m === chosen) ?? models[0];
  return (
    <div className="grid max-w-5xl content-start gap-4 overflow-y-auto p-5">
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <Choice
          label="Model"
          value={model ?? ""}
          of={models.map((m) => [m, m])}
          onChange={setChosen}
        />
        <Choice
          label="Role"
          value={role}
          of={[
            [ANYONE, "Any caller"],
            ...project.schema.roles.map(
              (r) => [r, `Holds ${r}`] as [string, string],
            ),
          ]}
          onChange={setRole}
        />
        <p className="text-muted-foreground">
          What the app runs: the rules are part of every statement.
        </p>
      </div>
      {error ? (
        <p className="text-sm text-destructive">{error.message}</p>
      ) : null}
      {data?.filters.length === 0 ? (
        <p className="text-sm">No model has rules yet.</p>
      ) : null}
      {data?.filters
        .filter((f) => f.model === model)
        .map((f) => (
          <section key={f.target} className="rounded-lg border">
            <header className="flex items-center justify-between border-b px-3 py-1.5">
              <h2 className="font-mono text-sm">{f.target}</h2>
              <Button
                size="sm"
                variant="ghost"
                title="With a caller and tenant of the seeds, to run and change in the Data tab"
                onClick={() =>
                  navigator.clipboard.writeText(f.sample).then(
                    () => toast.success("Copied as a statement to run"),
                    () => toast.error("The clipboard is not available"),
                  )
                }
              >
                <Copy /> Copy to run
              </Button>
            </header>
            <pre className="overflow-x-auto p-3 font-mono text-xs">{f.sql}</pre>
          </section>
        ))}
    </div>
  );
}

function Choice({
  label,
  value,
  of,
  onChange,
}: {
  label: string;
  value: string;
  of: [string, string][];
  onChange: (value: string) => void;
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger size="sm" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {of.map(([v, text]) => (
          <SelectItem key={v} value={v}>
            {text}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
