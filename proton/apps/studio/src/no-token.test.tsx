import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

/** What is kept for the address, in memory. */
function storage() {
  const kept = new Map<string, string>();
  const store = {
    getItem: (k: string) => kept.get(k) ?? null,
    setItem: (k: string, v: string) => void kept.set(k, v),
    removeItem: (k: string) => void kept.delete(k),
    clear: () => kept.clear(),
  };
  vi.stubGlobal("localStorage", store);
  return store;
}

describe("Studio without a token", () => {
  afterEach(() => {
    cleanup();
    vi.resetModules();
    vi.unstubAllGlobals();
  });

  it("says how to open it, keeps a pasted address's token, and asks nothing", async () => {
    const localStorage = storage();
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const reload = vi.fn();
    vi.stubGlobal("location", { ...window.location, hash: "", reload });
    const { Gate } = await import("./no-token");
    render(<Gate>Studio</Gate>);
    expect(screen.queryByText("Studio")).toBeNull();
    expect(screen.getByRole("heading").textContent).toMatch(/its address/);
    const field = screen.getByLabelText("The address Proton printed");
    await userEvent.type(field, "no token here");
    await userEvent.click(screen.getByRole("button", { name: "Open" }));
    expect(screen.getByRole("alert").textContent).toMatch(/no token/);
    await userEvent.clear(field);
    await userEvent.type(
      field,
      "http://127.0.0.1:4000/#token=0123456789abcdef0123",
    );
    await userEvent.click(screen.getByRole("button", { name: "Open" }));
    expect(localStorage.getItem("proton-token")).toBe("0123456789abcdef0123");
    expect(reload).toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("shows Studio with a token, and how to get another when it is refused", async () => {
    const localStorage = storage();
    localStorage.setItem("proton-token", "0123456789abcdef0123");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("{}", { status: 401 })),
    );
    const { Gate } = await import("./no-token");
    const { ask } = await import("./server");
    render(<Gate>Studio</Gate>);
    expect(screen.getByText("Studio")).toBeTruthy();
    await expect(ask("/project")).rejects.toThrow();
    expect(await screen.findByText(/started again/)).toBeTruthy();
    expect(localStorage.getItem("proton-token")).toBeNull();
  });
});
