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
import type { Editing } from "./editing";
import type { Ui } from "./ui";

const said = vi.hoisted(() => ({
  theme: { file: null as string | null, variables: [] as object[] },
  asked: [] as string[],
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }));
vi.mock("@atom/ui/navigation", () => ({
  Link: (props: object) => <a {...props} />,
}));
vi.mock("../agent-context", () => ({
  useAgents: () => ({
    agents: "none",
    request: async ({ task }: { task: string }) => said.asked.push(task),
  }),
}));
vi.mock("../server", () => ({
  ask: async (path: string, { body }: { body?: object }) => {
    if (body) said.asked.push(`${path} ${JSON.stringify(body)}`);
    return path === "/ui/theme" ? said.theme : null;
  },
}));

import { toHex } from "@atom/canvas/colour";
import { contrast } from "./colour";
import { ThemePanel } from "./theme";

const of = (all: Record<string, string>) =>
  Object.entries(all).map(([name, value]) => ({
    name,
    value,
    kind: value.startsWith("#")
      ? "colour"
      : value.endsWith("px")
        ? "length"
        : "other",
  }));
const MAIN = {
  "--line": "#eeeeee",
  "--look-text": "#111111",
  "--look-primary": "#112233",
  "--look-accent": "#445566",
  "--look-background": "#ffffff",
  "--look-radius": "8px",
  "--hover": "color-mix(in srgb, var(--look-primary), white)",
};
const night = {
  label: "Night",
  colors: { primary: "#1", accent: "#2", background: "#3", text: "#4" },
};
const ui = {
  settings: { font: "Modern" },
  ideas: { palettes: [night] },
  offers: {
    palettes: [],
    fonts: ["Modern", "Swiss"].map((label) => ({
      label,
      heading: label,
      body: "Inter",
    })),
  },
} as unknown as Ui;

const editor = {
  tryTheme: vi.fn(),
  theme: vi.fn(async () => {}),
  undo: vi.fn(),
  redo: vi.fn(),
};
async function show(
  variables: Record<string, string>,
  file = "ui/a.css",
  board: object = { distant: false },
) {
  said.theme = { file: file || null, variables: of(variables) };
  const editing = { board, editor, state: { undoable: 1, redoable: 0 } };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ThemePanel
        ui={ui}
        of={editing as unknown as Editing}
        onClose={vi.fn()}
      />
    </QueryClientProvider>,
  );
  await screen.findByLabelText("Fonts");
}
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  said.asked.length = 0;
});

it("tries a color as it is dragged, and writes it once, when let go", async () => {
  await show(MAIN);
  expect(
    screen.getAllByLabelText(/./, { selector: "[type=color]" }).map((e) => {
      return e.getAttribute("aria-label");
    }),
  ).toEqual(["primary", "accent", "background", "text", "line"]);
  const primary = screen.getByLabelText("primary");
  for (const value of ["#0000aa", "#0000bb"])
    fireEvent.input(primary, { target: { value } });
  expect(editor.tryTheme).toHaveBeenLastCalledWith({
    "--look-primary": "#0000bb",
  });
  expect(editor.theme).not.toHaveBeenCalled();
  primary.dispatchEvent(new Event("change", { bubbles: true }));
  await waitFor(() => expect(editor.theme).toHaveBeenCalledTimes(1));
  expect(editor.theme).toHaveBeenCalledWith(
    { "--look-primary": "#0000bb" },
    { "--look-primary": "#112233" },
  );
});

it("keeps the unit of a size, and takes back one that is left empty", async () => {
  await show(MAIN);
  const radius = screen.getByLabelText("radius");
  fireEvent.input(radius, { target: { value: "12" } });
  radius.dispatchEvent(new Event("change", { bubbles: true }));
  expect(editor.theme).toHaveBeenCalledWith(
    { "--look-radius": "12px" },
    { "--look-radius": "8px" },
  );
  fireEvent.input(radius, { target: { value: "" } });
  radius.dispatchEvent(new Event("change", { bubbles: true }));
  expect(editor.tryTheme).toHaveBeenLastCalledWith({ "--look-radius": null });
  expect(editor.theme).toHaveBeenCalledTimes(1);
});

it("gives all main colors at once with a palette, and says why it could not", async () => {
  await show(MAIN);
  editor.theme.mockRejectedValueOnce(new Error("it changed"));
  fireEvent.click(screen.getByRole("button", { name: /Night/ }));
  expect(editor.theme).toHaveBeenCalledWith(
    {
      "--look-primary": "#1",
      "--look-accent": "#2",
      "--look-background": "#3",
      "--look-text": "#4",
    },
    expect.objectContaining({ "--look-text": "#111111" }),
  );
  await waitFor(() => expect(toast.error).toHaveBeenCalledWith("it changed"));
});

it("changes a theme with other names too, without palettes", async () => {
  await show({ "--bg": "#ffffff", "--ink": "#eeeeee" });
  screen.getByLabelText("bg");
  expect(screen.queryByRole("button", { name: /Night/ })).toBeNull();
  fireEvent.click(
    screen.getByRole("button", { name: "Have the agent name them" }),
  );
  expect(said.asked).toEqual(["name_theme"]);
});

it("says when the screens are too far to change as one looks", async () => {
  const zoomTo = vi.fn();
  await show(MAIN, "ui/a.css", { distant: true, zoomTo });
  fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
  expect(zoomTo).toHaveBeenCalled();
});

it("offers to have a theme made where there is none", async () => {
  await show({}, "");
  screen.getByRole("button", { name: "Have the agent make one" });
  expect(screen.queryByText("Colors")).toBeNull();
});

it("says when the text is hard to read", async () => {
  await show({ ...MAIN, "--look-text": "#999999" });
  screen.getByText(/its contrast is 2.8/);
  cleanup();
  await show(MAIN);
  expect(screen.queryByText(/hard to read/)).toBeNull();
  expect(toHex("#abc")).toBe("#aabbcc");
  expect(contrast("#000", "#ffffff")).toBe(21);
  expect(contrast("var(--x)", "#fff")).toBeNull();
});

it("has the agent put other fonts in, once they are kept", async () => {
  await show(MAIN);
  const change = () =>
    screen.queryByRole("button", { name: "Have the agent put them in" });
  expect(change()).toBeNull();
  Element.prototype.scrollIntoView ??= () => {};
  fireEvent.keyDown(screen.getByLabelText("Fonts"), { key: "Enter" });
  fireEvent.keyDown(await screen.findByRole("option", { name: /^Swiss/ }), {
    key: "Enter",
  });
  fireEvent.click(change() as HTMLElement);
  await waitFor(() =>
    expect(said.asked).toEqual(['/ui {"font":"Swiss"}', "set_fonts"]),
  );
});
