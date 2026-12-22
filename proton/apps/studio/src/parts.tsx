import { cn } from "@atom/ui/cn";
import { LoaderCircle } from "lucide-react";
import { StatusIcon } from "./status";
import type { Part } from "./wizard";

/** What of the asked for is there and holds, as the agent makes it. What is
 * wrong is said, in the short list as a hint. */
export function Parts({
  parts,
  working,
  short,
  className,
}: {
  parts: Part[];
  working: boolean;
  short?: boolean;
  className?: string;
}) {
  const next = parts.findIndex((p) => p.stands === "missing");
  return (
    <ol className={cn("text-sm", className)}>
      {parts.map(({ name, stands, why }, i) => (
        <li
          key={name}
          title={short && why.length ? why.join("\n") : undefined}
          className={cn(
            "flex items-start gap-1.5",
            stands === "missing" && "text-muted-foreground",
          )}
        >
          <span className="flex h-5 shrink-0 items-center">
            {stands === "valid" ? (
              <StatusIcon status="good" label="Holds" />
            ) : stands === "invalid" ? (
              <StatusIcon
                // An agent at work may be about to mend it.
                status={working ? "wait" : "bad"}
                label="Does not hold yet"
              />
            ) : i === next && working ? (
              <LoaderCircle className="size-4 animate-spin text-link" />
            ) : (
              <StatusIcon status="quiet" label="Not yet" />
            )}
          </span>
          <div className="min-w-0">
            {name}
            {short
              ? null
              : why.map((w) => (
                  <p key={w} className="break-words text-muted-foreground">
                    {w}
                  </p>
                ))}
          </div>
        </li>
      ))}
    </ol>
  );
}
