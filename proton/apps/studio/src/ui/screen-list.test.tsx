import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Ui } from "./ui";

const said = vi.hoisted(() => ({ agents: "none", change: vi.fn() }));
vi.mock("../agent-context", () => ({
  useAgents: () => ({ agents: said.agents }),
}));
vi.mock("../work", () => ({
  useWork: () => ({ isPending: false, mutate: said.change }),
}));

import { ScreenList } from "./screen-list";

afterEach(() => {
  cleanup();
  said.agents = "none";
  said.change.mockClear();
});

const of = (id: string, title: string) => ({ id, title, roles: ["admin"] });
const visit = (screen: string, problems: string[], picture: string | null) => ({
  screen,
  role: "admin",
  person: "Ada",
  path: "/",
  problems,
  notes: [],
  picture,
});
const ui = {
  plan: [of("orders", "Orders"), of("order", "Order"), of("new", "New order")],
  suggested: [of("orders", "Orders"), of("tags", "Tags")],
  sign_in: "sign-in",
  made: [
    { name: "sign-in", stands: "valid", why: [] },
    { name: "orders", stands: "valid", why: [] },
    {
      name: "order",
      stands: "invalid",
      why: ["As admin: no title", "The UI changed since it was opened"],
    },
    { name: "new", stands: "missing", why: [] },
  ],
  report: [visit("orders", [], null), visit("order", ["no title"], "x.png")],
} as unknown as Ui;

it("says of each screen how it stands, and all that is wrong once opened", () => {
  render(<ScreenList ui={ui} />);
  const rows = within(screen.getByRole("list", { name: "Screens" }));
  // What is wrong comes first.
  expect(rows.getAllByRole("listitem").map((r) => r.textContent)).toEqual([
    "OrderAs admin: no title, and 1 more",
    "Sign in",
    "Orders",
    "New order",
  ]);
  expect(screen.getAllByLabelText("Holds")).toHaveLength(2);
  expect(screen.queryByRole("button", { name: /Leave out/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: /Has problems/ }));
  expect(screen.getByText("The UI changed since it was opened")).toBeTruthy();
  expect(screen.getByRole("button", { name: "admin" })).toBeTruthy();
});

it("leaves screens out and takes them again, but not from an agent's hands", () => {
  const { rerender } = render(<ScreenList ui={ui} choose />);
  // To choose from, each stays in its place.
  const rows = within(screen.getByRole("list", { name: "Screens" }));
  expect(rows.getAllByRole("listitem")[0].textContent).toBe("Sign in");
  fireEvent.click(screen.getByRole("button", { name: "Leave out Order" }));
  fireEvent.click(screen.getByRole("button", { name: "Add Tags" }));
  expect(said.change.mock.calls.map((c) => c[0])).toEqual([
    { do: "remove", id: "order" },
    { do: "add", id: "tags" },
  ]);
  expect(
    screen.queryByRole("button", { name: "Leave out Sign in" }),
  ).toBeNull();
  said.agents = "working";
  rerender(<ScreenList ui={ui} choose />);
  expect(screen.queryByRole("button", { name: /Leave out|Add/ })).toBeNull();
  // It may be about to mend what is wrong.
  expect(screen.getByLabelText("Does not hold yet")).toBeTruthy();
});
