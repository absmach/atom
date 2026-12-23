import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, expect, it, vi } from "vitest";
import type { Ui } from "./ui";

const said = vi.hoisted(() => ({
  /** What was asked of the server, and of an agent, in order. */
  asked: [] as string[],
  answer: [] as ((ok: boolean) => void)[],
  theme: { file: "ui/a.css", variables: [] as object[] },
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }));
vi.mock("@atom/ui/navigation", () => ({
  useNavigation: () => ({ navigate: vi.fn() }),
  Link: (props: object) => <a {...props} />,
}));
vi.mock("../agent-context", () => ({
  useAgents: () => ({
    agents: "none",
    chosen: { kind: "claude", label: "Claude Code" },
    request: async ({ task }: { task: string }) => said.asked.push(task),
  }),
}));
vi.mock("../server", () => ({
  ask: (path: string, { body = {} }: { body?: object }) => {
    said.asked.push(`${path} ${Object.keys(body)}`);
    if (path === "/ui/theme") return Promise.resolve(said.theme);
    if (path !== "/ui" && path !== "/ui/screens") return Promise.resolve(null);
    return new Promise((done, fail) =>
      said.answer.push((ok) => (ok ? done(null) : fail(new Error("no")))),
    );
  },
}));

import { Look } from "./look";

afterEach(() => {
  cleanup();
  said.asked.length = 0;
  said.answer.length = 0;
});

const shop = { id: "orders", title: "Orders", roles: ["admin"] };
const ui = (plan: object[]) =>
  ({
    plan,
    suggested: [shop],
    made: [],
    found: [],
    report: [],
    blind: [],
    people: [],
    sign_in: "sign-in",
    settings: { dev: "", notes: "", technology: "" },
    offers: {
      styles: [],
      technologies: [["React", "x"]],
      devices: ["desktop", "phone"],
      palettes: [],
      fonts: [],
      layouts: [
        ["Sidebar", "x"],
        ["Top bar", "x"],
      ],
    },
    ideas: { asked: true, making: false, questions: [], palettes: [] },
  }) as unknown as Ui;
const look = (plan: object[], dev = "") =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Look ui={{ ...ui(plan), settings: { ...ui(plan).settings, dev } }} />
    </QueryClientProvider>,
  );
const make = () => screen.getByRole("button", { name: "Make the UI" });
const answer = async (ok: boolean) => {
  await waitFor(() => expect(said.answer.length).toBeGreaterThan(0));
  said.answer.shift()?.(ok);
};
const settle = () => new Promise((r) => setTimeout(r, 20));

it("asks the agent only once each choice is in the file, one after another", async () => {
  look([shop]);
  fireEvent.click(screen.getByText("Sidebar"));
  fireEvent.click(screen.getByText("phone"));
  fireEvent.click(make());
  await settle();
  expect(said.asked).toEqual(["/ui layout"]);
  await answer(true);
  await waitFor(() => expect(said.asked).toHaveLength(2));
  await settle();
  expect(said.asked).toEqual(["/ui layout", "/ui device"]);
  await answer(true);
  await waitFor(() => expect(said.asked.at(-1)).toBe("build_ui"));
});

it("does not ask with a choice that was not kept, and does the next time", async () => {
  look([shop]);
  fireEvent.click(screen.getByText("Sidebar"));
  fireEvent.click(make());
  await answer(false);
  await settle();
  expect(said.asked).toEqual(["/ui layout"]);
  await waitFor(() => expect(make().hasAttribute("disabled")).toBe(false));
  fireEvent.click(make());
  await waitFor(() => expect(said.asked.at(-1)).toBe("build_ui"));
});

it("asks only once a screen is left out, and not when it could not be", async () => {
  look([shop]);
  fireEvent.click(screen.getByRole("button", { name: "1 screens" }));
  fireEvent.click(screen.getByRole("button", { name: "Leave out Orders" }));
  fireEvent.click(make());
  await settle();
  expect(said.asked).toEqual(["/ui/screens do,id"]);
  await answer(false);
  await settle();
  expect(said.asked).toHaveLength(1);
  await waitFor(() => expect(make().hasAttribute("disabled")).toBe(false));
  fireEvent.click(make());
  await waitFor(() => expect(said.asked.at(-1)).toBe("build_ui"));
});

it("does not ask when an earlier change was not kept, though the last was", async () => {
  look([shop]);
  fireEvent.click(screen.getByRole("button", { name: "1 screens" }));
  fireEvent.click(screen.getByRole("button", { name: "Leave out Orders" }));
  await settle();
  fireEvent.click(screen.getByText("Sidebar"));
  fireEvent.click(make());
  await answer(false);
  await answer(true);
  await settle();
  expect(said.asked).toEqual(["/ui/screens do,id", "/ui layout"]);
  expect(toast.error).toHaveBeenLastCalledWith(
    "Not kept: the screen orders (no). Look again, then go on.",
  );
  // Told, it is the person's to go on.
  fireEvent.click(make());
  await waitFor(() => expect(said.asked.at(-1)).toBe("build_ui"));
});

it("asks once what failed was kept after all", async () => {
  look([shop]);
  fireEvent.click(screen.getByText("Sidebar"));
  await answer(false);
  await settle();
  fireEvent.click(screen.getByText("Top bar"));
  await answer(true);
  await settle();
  fireEvent.click(make());
  await waitFor(() => expect(said.asked.at(-1)).toBe("build_ui"));
});

it("waits for a change that was made before another tab was opened", async () => {
  look([shop]);
  fireEvent.click(screen.getByText("Sidebar"));
  cleanup();
  look([shop]);
  fireEvent.click(make());
  await settle();
  expect(said.asked).toEqual(["/ui layout"]);
  await answer(true);
  await waitFor(() => expect(said.asked.at(-1)).toBe("build_ui"));
});

it("makes no UI without a screen", () => {
  look([]);
  expect(make().hasAttribute("disabled")).toBe(true);
  screen.getByText(/Every screen is left out/);
});

it("says what making a UI again means, and the way to change less", async () => {
  look([shop]);
  expect(screen.queryByText("Remake the UI")).toBeNull();
  cleanup();
  look([shop], "npm run dev");
  screen.getByRole("heading", { name: "Remake the UI" });
  expect(
    screen
      .getByRole("link", { name: "Theme on the canvas" })
      .getAttribute("href"),
  ).toBe("/ui?view=canvas&panel=theme");
  screen.getByRole("button", { name: "Make it again with this" });
  // The settings do not follow a theme with names of its own.
  await screen.findByText(/what was changed in Theme since/);
  cleanup();
  said.theme.variables = ["primary", "accent", "background", "text"].map(
    (n) => ({ name: `--look-${n}`, value: "#111111", kind: "colour" }),
  );
  look([shop], "npm run dev");
  await settle();
  expect(screen.queryByText(/what was changed in Theme since/)).toBeNull();
});

it("asks an agent for ideas only when told to", async () => {
  const fresh = { ...ui([shop]) };
  fresh.ideas = { ...fresh.ideas, asked: false };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Look ui={fresh} />
    </QueryClientProvider>,
  );
  await settle();
  expect(said.asked).toEqual([]);
  // It says who is asked, and what they are told.
  expect(screen.getByText(/Claude Code.*description.*screens/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Suggest ideas" }));
  await waitFor(() => expect(said.asked).toEqual(["/ui/ideas agent"]));
});
