// What the project runs beside Atom and its UI, from its `compose.yaml`.

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { RotateCcw } from "lucide-react";
import { type Offer, type Run, type Service, said } from "./running";
import { ask } from "./server";
import { useWork } from "./work";

export function Services({ heard }: { heard: Run["heard"] }) {
  const { compose, services, no_services } = heard;
  const again = useWork(() => ask("/run/services", { body: {} }));
  const wrong =
    no_services ??
    (typeof compose === "object" && "wrong" in compose ? compose.wrong : null);
  return (
    <>
      {typeof compose === "object" && "waits" in compose ? (
        <Agree
          offer={compose.waits}
          runs={services.length > 0}
          failed={said(heard.state, "failed") !== undefined}
        />
      ) : null}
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

/** Nothing of the file runs before the person agrees: an agent may have
 * written it, and a container can be given all there is on this machine. */
function Agree({
  offer,
  runs,
  failed,
}: {
  offer: Offer;
  runs: boolean;
  /** Atom did not start, maybe for what this mends. */
  failed: boolean;
}) {
  const agree = useWork(() => ask("/run/services", { body: { id: offer.id } }));
  return (
    <Alert>
      <AlertTitle>
        {offer.changed ? "compose.yaml changed" : "Run what compose.yaml adds?"}
      </AlertTitle>
      <AlertDescription>
        <p>
          {failed
            ? "Atom was started without this change. "
            : runs
              ? "What you agreed to before still runs. "
              : null}
          A service can reach any file and program of this machine that it asks
          for, so look at what each is given.
        </p>
        <ul className="w-full">
          {offer.services.map(([name, of]) => (
            <li key={name}>
              <span className="font-medium text-foreground">{name}</span>{" "}
              <span className="font-mono text-xs">{of}</span>
            </li>
          ))}
        </ul>
        <details className="w-full">
          <summary className="cursor-pointer">All it says</summary>
          <pre className="mt-2 max-h-96 overflow-auto rounded border bg-muted p-3 font-mono text-xs">
            {offer.text}
          </pre>
        </details>
        <Button
          size="sm"
          className="mt-1"
          disabled={agree.isPending}
          onClick={() => agree.mutate()}
        >
          {failed ? "Start with it" : "Run them"}
        </Button>
      </AlertDescription>
    </Alert>
  );
}
