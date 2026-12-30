// What the project runs beside Atom and its UI, from its `compose.yaml`.

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { RotateCcw } from "lucide-react";
import type { Run, Service } from "./running";
import { ask } from "./server";
import { useWork } from "./work";

export function Services({ heard }: { heard: Run["heard"] }) {
  const { compose, services, no_services } = heard;
  const again = useWork(() => ask("/run/services", { body: {} }));
  const wrong =
    no_services ?? (typeof compose === "object" ? compose.wrong : null);
  return (
    <>
      {wrong ? (
        <Alert variant="destructive">
          <AlertTitle>
            {services.length > 0
              ? "The other services run as they were"
              : "The other services do not run"}
          </AlertTitle>
          <AlertDescription className="font-mono whitespace-pre-wrap">
            {wrong}
          </AlertDescription>
        </Alert>
      ) : null}
      {services.length > 0 || no_services ? (
        <section className="rounded-lg border bg-card p-4 text-sm">
          <div className="flex items-start justify-between gap-3">
            <div>
              <h2 className="font-semibold">Other services</h2>
              <p className="text-muted-foreground">
                From compose.yaml. Start them again after a change to a file
                they read.
              </p>
            </div>
            <Button
              variant="outline"
              disabled={again.isPending}
              onClick={() => again.mutate()}
            >
              <RotateCcw /> Start again
            </Button>
          </div>
          {services.length > 0 ? (
            <ul className="mt-3 divide-y border-t">
              {services.map((s) => (
                <li
                  key={s.name}
                  className="flex items-center gap-3 pt-2 not-last:pb-2"
                >
                  <span className="font-medium">{s.name}</span>
                  <State of={s.state} />
                  <span className="ml-auto font-mono text-xs text-muted-foreground">
                    {s.ports.join(", ")}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : null}
    </>
  );
}

const STATES = {
  running: "Running",
  done: "Done",
  starting: "Starting…",
  unhealthy: "Not healthy",
  restarting: "Keeps ending",
};

function State({ of }: { of: Service["state"] }) {
  const bad =
    typeof of === "object" || of === "unhealthy" || of === "restarting";
  return (
    <Badge variant={bad ? "destructive" : "secondary"}>
      {typeof of === "object" ? `Ended with code ${of.failed}` : STATES[of]}
    </Badge>
  );
}
