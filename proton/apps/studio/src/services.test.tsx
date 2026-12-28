import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { Run } from "./running";
import { Services } from "./services";

const asked: unknown[] = [];
vi.mock("./server", () => ({
  ask: async (path: string, { body }: { body: unknown }) => {
    asked.push([path, body]);
  },
}));
afterEach(() => {
  cleanup();
  asked.length = 0;
});

const show = (heard: Partial<Run["heard"]>) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Services
        heard={
          {
            compose: "taken",
            services: [],
            no_services: null,
            ...heard,
          } as Run["heard"]
        }
      />
    </QueryClientProvider>,
  );

it("has nothing to say of a project without a compose.yaml", () => {
  expect(show({}).container.textContent).toBe("");
});

it("runs only the file the person was shown", async () => {
  show({
    compose: {
      waits: {
        id: "a1",
        changed: false,
        services: [["redis", "redis:8-alpine"]],
        text: '{ "privileged": true }',
      },
    },
  });
  screen.getByText("redis:8-alpine");
  screen.getByText(/privileged/);
  await userEvent.click(screen.getByRole("button", { name: "Run them" }));
  expect(asked).toEqual([["/run/services", { id: "a1" }]]);
});

it("offers a changed file after a failed start", () => {
  show({
    state: { failed: "Atom does not start" },
    compose: { waits: { id: "a1", changed: true, services: [], text: "" } },
  });
  screen.getByText("compose.yaml changed");
  screen.getByText(/started without this change/);
  screen.getByRole("button", { name: "Start with it" });
});

it("says how each is and starts them again", async () => {
  show({
    services: [
      { name: "redis", state: "running", ports: ["127.0.0.1:6379→6379"] },
      { name: "bus", state: { failed: 3 }, ports: [] },
    ],
    compose: { wrong: "compose.yaml: line 3" },
  });
  screen.getByText("Running");
  screen.getByText("127.0.0.1:6379→6379");
  screen.getByText("Ended with code 3");
  screen.getByText("The other services run as they were");
  await userEvent.click(screen.getByRole("button", { name: "Start again" }));
  expect(asked).toEqual([["/run/services", {}]]);
});
