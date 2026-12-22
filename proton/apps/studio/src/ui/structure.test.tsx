import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const FILE = `export function A() {
  return (
    <main>
      <h1>Shop</h1>
      {[1].map((i) => <li key={i}>{i}</li>)}
    </main>
  );
}
`;

const asked: { path: string; body: unknown }[] = [];
let file = FILE;
/** Holds the next read of the source until it is let go. */
let hold: Promise<void> | null = null;

vi.mock("../server", () => ({
  ServerError: class extends Error {
    constructor(
      message: string,
      readonly status: number,
    ) {
      super(message);
    }
  },
  ask: async (path: string, init: { body?: unknown } = {}) => {
    asked.push({ path, body: init.body });
    if (path.startsWith("/ui/source")) {
      const held = hold;
      hold = null;
      if (held) await held;
      return { text: file };
    }
    if (path === "/ui/edit") {
      file = (init.body as { after: string }).after;
      return { file: "src/a.tsx", undoable: 1 };
    }
    if (path === "/ui/edit/undo") {
      file = FILE;
      return { file: "src/a.tsx", undoable: 0 };
    }
    throw new Error(`not asked for in this test: ${path}`);
  },
}));

const { Structure } = await import("./structure");

function show(at: string, props: Partial<Parameters<typeof Structure>[0]>) {
  const client = new QueryClient();
  return render(
    <QueryClientProvider client={client}>
      <Structure
        at={at}
        disabled={false}
        onWritten={() => {}}
        onGone={() => {}}
        {...props}
      />
    </QueryClientProvider>,
  );
}

describe("the element's structure", () => {
  afterEach(() => {
    cleanup();
    asked.length = 0;
    file = FILE;
    hold = null;
  });

  it("writes a copy right after the element, and keeps it picked", async () => {
    const written = vi.fn();
    const gone = vi.fn();
    show("src/a.tsx:4:6", { onWritten: written, onGone: gone });
    const duplicate = await screen.findByRole("button", { name: /Duplicate/ });
    await waitFor(() => expect(duplicate).toBeEnabled());
    fireEvent.click(duplicate);
    await waitFor(() => expect(written).toHaveBeenCalledWith(1));
    expect(file).toContain("      <h1>Shop</h1>\n      <h1>Shop</h1>\n");
    expect(gone).not.toHaveBeenCalled();
  });

  it("lets go of an element it removed or put in a box", async () => {
    const gone = vi.fn();
    show("src/a.tsx:4:6", { onGone: gone });
    const remove = await screen.findByRole("button", { name: /Remove/ });
    await waitFor(() => expect(remove).toBeEnabled());
    fireEvent.keyDown(window, { key: "Delete" });
    await waitFor(() => expect(gone).toHaveBeenCalled());
    expect(file).not.toContain("Shop");
  });

  it("removes nothing when another element took the picked one's place", async () => {
    const gone = vi.fn();
    show("src/a.tsx:4:6", { onGone: gone });
    const remove = await screen.findByRole("button", { name: /Remove/ });
    await waitFor(() => expect(remove).toBeEnabled());
    // Written meanwhile, out of this panel: a heading where Shop was.
    file = FILE.replace("<h1>Shop</h1>", "<h1>Sale</h1>\n      <h1>Shop</h1>");
    const before = file;
    fireEvent.click(remove);
    await waitFor(() =>
      expect(asked.filter((a) => a.path.startsWith("/ui/source")).length).toBe(
        2,
      ),
    );
    await new Promise((r) => setTimeout(r, 50));
    expect(asked.some((a) => a.path === "/ui/edit")).toBe(false);
    expect(file).toBe(before);
    expect(gone).not.toHaveBeenCalled();
  });

  it("does nothing before it knows what was picked", async () => {
    let go = () => {};
    hold = new Promise((r) => {
      go = r;
    });
    show("src/a.tsx:4:6", {});
    await waitFor(() => expect(asked.length).toBe(1));
    // While the source is on its way, another heading takes Shop's place.
    fireEvent.keyDown(window, { key: "Delete" });
    file = FILE.replace("<h1>Shop</h1>", "<h1>Sale</h1>\n      <h1>Shop</h1>");
    go();
    await new Promise((r) => setTimeout(r, 50));
    expect(asked.some((a) => a.path === "/ui/edit")).toBe(false);
  });

  it("says why what would break the code is not offered", async () => {
    // An element a callback makes is a value of code.
    show("src/a.tsx:5:22", {});
    const remove = await screen.findByRole("button", { name: /Remove/ });
    await waitFor(() =>
      expect(remove.getAttribute("title")).toMatch(/^Not here: .*value of/),
    );
    expect(remove).toBeDisabled();
    expect(screen.getByRole("button", { name: /Group/ })).toBeEnabled();
  });

  it("waits for a typed change to be saved or dropped", async () => {
    show("src/a.tsx:4:6", { disabled: true });
    expect(
      await screen.findByText("Save or cancel the change first."),
    ).toBeTruthy();
    fireEvent.keyDown(window, { key: "d", ctrlKey: true });
    await new Promise((r) => setTimeout(r, 50));
    expect(asked.some((a) => a.path === "/ui/edit")).toBe(false);
  });
});
