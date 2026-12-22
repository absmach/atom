// What the server says of the agents' work, taken into what the page has
// read. Small, so that it need not load the agents' pane.

import type { AgentEvent, Turn } from "@atom/agent";
import type { QueryClient } from "@tanstack/react-query";

export type Said = { turn: Turn; events: AgentEvent[] };

/** Take in one event, where the page has read those before it. */
export function hear(
  client: QueryClient,
  news: { turn: number; n: number; event: AgentEvent } | null,
) {
  const kind = news?.event.event;
  if (!news || kind === "started" || kind === "end")
    client.invalidateQueries({ queryKey: ["agent"] });
  if (!news) return;
  const key = ["agent-turn", news.turn];
  const now = client.getQueryData<Said>(key);
  if (now?.events.length === news.n)
    client.setQueryData<Said>(key, {
      ...now,
      events: [...now.events, news.event],
    });
  else if (!now || now.events.length < news.n)
    client.invalidateQueries({ queryKey: key });
}
