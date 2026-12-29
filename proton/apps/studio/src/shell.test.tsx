import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Project } from "./project";

const of = vi.hoisted(() => ({ project: {} as object }));
vi.mock("next-themes", () => ({
  useTheme: () => ({ resolvedTheme: "light", setTheme: () => {} }),
}));
vi.mock("./server", () => ({ token: "", ask: async () => ({}) }));
vi.mock("./project", () => ({
  useNews: () => true,
  useProject: () => ({ data: of.project }),
}));
vi.mock("./design/drafts", () => ({ useKeepDrafts: () => {} }));
vi.mock("./agent-context", () => ({
  useAgents: () => ({ agents: "none", pane: false, setPane: () => {} }),
}));
vi.mock("./next", async (real) => ({
  ...(await real<typeof import("./next")>()),
  useNext: () => ({}),
  NextLine: () => null,
}));
vi.mock("./projects", () => ({ ProjectMenu: () => null }));
vi.mock("./run-button", () => ({ RunButton: () => null }));
vi.mock("./update", () => ({ Update: () => null }));
vi.mock("./agents", () => ({ AgentPane: () => null }));
vi.mock("./guide", () => ({ Guide: () => <p>the guide</p> }));
vi.mock("./new-app", () => ({ NewApp: () => <p>what to build</p> }));
vi.mock("./design/design", () => ({ ModelTab: () => <p>the model</p> }));
vi.mock("./data", () => ({ DataTab: () => <p>the data</p> }));
vi.mock("./access", () => ({ AccessTab: () => null }));
vi.mock("./app", () => ({ AppTab: () => null }));
vi.mock("./run", () => ({ RunTab: () => null }));

import { StudioNavigation } from "./navigation";
import { Shell } from "./shell";

afterEach(cleanup);

/** Its parts load as they are first shown. */
async function open(path: string, empty: boolean) {
  history.replaceState(null, "", path);
  of.project = { empty, embedded: false } as Project;
  await act(async () => {
    render(
      <StudioNavigation>
        <Shell />
      </StudioNavigation>,
    );
  });
}
const tabs = () =>
  [
    ...screen.getByRole("navigation", { name: "Studio" }).querySelectorAll("a"),
  ].map((a) => a.textContent);

it("leads from the guide back to a new app, where there is none yet", async () => {
  await open("/guide", true);
  await screen.findByText("the guide");
  expect(tabs()).toEqual(["New app"]);
  await act(async () => {
    fireEvent.click(screen.getByRole("link", { name: "New app" }));
  });
  await screen.findByText("what to build");
  expect(location.pathname).toBe("/");
});

it("asks for a new app at every address of a folder without one", async () => {
  await open("/data", true);
  await screen.findByText("what to build");
});

it("has every tab once there is an app", async () => {
  await open("/data", false);
  await screen.findByText("the data");
  expect(tabs()).toEqual(["Model", "Data", "Access", "App", "Run"]);
});
