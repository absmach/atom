import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const server = vi.hoisted(() => ({
  turns: {} as unknown,
  sent: [] as { text: string; after: number | null }[],
  begin: Promise.resolve(),
}));
vi.mock("./server", () => ({
  ask: async (path: string, how?: { body?: never }) => {
    if (path === "/turns" && how?.body) {
      server.sent.push(how.body);
      await server.begin;
    }
    if (path === "/turns") return server.turns;
    if (path === "/terminals")
      return {
        agents: [{ kind: "pi", label: "Pi", installed: true }],
        open: [],
      };
    return path === "/studio/view" ? {} : [];
  },
}));
vi.mock("./project", () => ({
  useProject: () => ({ data: { embedded: false } }),
}));

import { AgentsProvider } from "./agent-context";
import { Asked, Work } from "./work-pane";

const client = new QueryClient();

/** The last turn is at work, or ended so. */
async function last(status: string, waiting: number | null = null) {
  const working = status === "running";
  const turn = {
    id: 1,
    agent: "pi",
    prompt: "First",
    conversation: "s1",
    status: working ? status : { ended: status },
    held: [],
  };
  server.turns = { working, waiting, turns: [{ turn, events: [] }] };
  await act(() => client.invalidateQueries({ queryKey: ["turns"] }));
}

const box = () => screen.getByLabelText("Ask the agent");
const texts = () => server.sent.map((s) => s.text);

beforeEach(async () => {
  Element.prototype.scrollIntoView = () => {};
  server.sent = [];
  await last("running");
  render(
    <QueryClientProvider client={client}>
      <AgentsProvider>
        <Asked />
        <Work />
      </AgentsProvider>
    </QueryClientProvider>,
  );
  await screen.findByRole("button", { name: "Stop the agent" });
  await userEvent.type(box(), "Then this{Enter}");
  await userEvent.type(box(), "And that{Enter}");
  expect(texts()).toEqual([]);
  expect(screen.getAllByRole("listitem").length).toBe(2);
});
afterEach(() => {
  cleanup();
  client.clear();
});

it("sends what was typed meanwhile as one request, once the agent is done", async () => {
  await userEvent.type(box(), "not yet sent");
  await last("done");
  await waitFor(() => expect(texts()).toEqual(["Then this\n\nAnd that"]));
  expect(server.sent[0].after).toBe(1);
  expect(screen.queryByRole("listitem")).toBeNull();
  expect(box()).toHaveProperty("value", "not yet sent");
});

it("waits for a person after a turn that was stopped", async () => {
  await last("stopped");
  await screen.findByRole("button", { name: "Send" });
  expect(texts()).toEqual([]);
  await userEvent.type(box(), "Or rather this{Enter}");
  expect(texts()).toEqual(["Then this\n\nAnd that\n\nOr rather this"]);
});

it("waits until a person has agreed to the turn before", async () => {
  await last("waiting", 1);
  await screen.findByPlaceholderText("Accept or undo its work first");
  expect(texts()).toEqual([]);
  await last("waiting");
  await waitFor(() => expect(texts()).toEqual(["Then this\n\nAnd that"]));
});

it("takes more while a request is on its way, and gives back one that is refused", async () => {
  await last("stopped");
  await screen.findByRole("button", { name: "Send" });
  let refuse = (_: Error) => {};
  server.begin = new Promise((_, no) => {
    refuse = no;
  });
  await userEvent.type(box(), "Go on{Enter}");
  await userEvent.type(box(), "More{Enter}typing");
  expect(screen.getAllByRole("listitem").length).toBe(3);
  await act(async () => refuse(new Error("no agent")));
  expect(box()).toHaveProperty("value", "Go on\n\ntyping");
  expect(screen.getAllByRole("listitem").length).toBe(3);
  expect(texts().length).toBe(1);
  server.begin = Promise.resolve();
});

it("takes one back into the box", async () => {
  await userEvent.click(
    screen.getByRole("button", { name: "Take back: Then this" }),
  );
  expect(box()).toHaveProperty("value", "Then this");
  await last("done");
  await waitFor(() => expect(texts()).toEqual(["And that"]));
});

it("draws a line where a new conversation begins, and starts one once", async () => {
  await last("stopped");
  const begin = await screen.findByRole("button", { name: "New conversation" });
  const line = () => screen.queryByText(/the agent forgets what is above/);
  expect(line()).toBeNull();
  await userEvent.click(begin);
  expect(line()).toBeTruthy();
  expect(document.activeElement).toBe(box());
  await userEvent.type(box(), "Afresh{Enter}");
  await waitFor(() => expect(server.sent[0].after).toBeNull());
  expect(line()).toBeNull();
});
