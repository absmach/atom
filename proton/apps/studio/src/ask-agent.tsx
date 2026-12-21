import { Button } from "@atom/ui/button";
import { Sparkles } from "lucide-react";
import * as React from "react";
import { type Task, useAgents } from "./agent-context";

/** Hands a task to the agent, with what the project is. */
export function AskAgent({
  task,
  children,
  ...props
}: { task: Task } & Omit<React.ComponentProps<typeof Button>, "onClick">) {
  const { request } = useAgents();
  const [asking, setAsking] = React.useState(false);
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
