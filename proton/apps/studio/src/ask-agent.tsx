import { Button } from "@atom/ui/button";
import { Sparkles } from "lucide-react";
import * as React from "react";
import { type Task, useAgents } from "./agent-context";
import { useEmbedded } from "./embedded";

/** Hands a task to the agent, with what the project is. Nothing where the
 * agents are another program's. */
export function AskAgent({
  task,
  children,
  ...props
}: { task: Task } & Omit<React.ComponentProps<typeof Button>, "onClick">) {
  const { request } = useAgents();
  const [asking, setAsking] = React.useState(false);
  if (useEmbedded()) return null;
  return (
    <Button
      size="sm"
      variant="outline"
      {...props}
      disabled={props.disabled || asking}
      onClick={() => {
        setAsking(true);
        request(task).finally(() => setAsking(false));
      }}
    >
      <Sparkles /> {children}
    </Button>
  );
}
