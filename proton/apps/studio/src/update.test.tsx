import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { Update } from "./update";

const server = vi.hoisted(() => ({ ask: vi.fn() }));
vi.mock("./server", () => ({ ask: server.ask }));

afterEach(() => {
  cleanup();
  server.ask.mockReset();
  sessionStorage.clear();
});

const found = { current: "2.0.0", newest: "2.0.1", by_hand: null };
const show = (of: object | null) => {
  server.ask.mockResolvedValueOnce(of);
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <Update />
    </QueryClientProvider>,
  );
};
const dialog = () => screen.queryByRole("alertdialog");
const click = async (name: string) =>
  userEvent.click(await screen.findByRole("button", { name }));

test("nothing is said without a newer release, or without an answer", async () => {
  for (const none of [
    null,
    { found: { ...found, newest: null }, later: false, windows: true },
  ]) {
    const asked = server.ask.mock.calls.length;
    show(none);
    await waitFor(() => expect(server.ask).toHaveBeenCalledTimes(asked + 1));
    expect(screen.queryByRole("button")).toBeNull();
    cleanup();
  }
});

test("it is offered as Studio starts, once, and later from the header", async () => {
  const of = { found, later: false, windows: true };
  show(of);
  await screen.findByRole("alertdialog");
  server.ask.mockResolvedValueOnce(null);
  await click("Not now");
  expect(server.ask).toHaveBeenLastCalledWith("/update", {
    method: "PUT",
    body: { version: "2.0.1" },
  });
  expect(dialog()).toBeNull();
  cleanup();

  // The page is loaded again.
  show(of);
  await click("2.0.1 is out");
  expect(dialog()).toBeTruthy();
  cleanup();

  // Studio is started again, after a "not now".
  sessionStorage.clear();
  show({ ...of, later: true });
  await screen.findByRole("button", { name: "2.0.1 is out" });
  expect(dialog()).toBeNull();
});

test("a release is installed only once a person agrees to what closes", async () => {
  show({ found, later: false, windows: true });
  await screen.findByText(/closes every open Studio.*opens this project again/);
  expect(server.ask).toHaveBeenCalledTimes(1);

  server.ask.mockRejectedValueOnce(new Error("no space left"));
  await click("Update");
  expect((await screen.findByRole("alert")).textContent).toBe("no space left");
  server.ask.mockResolvedValueOnce({ said: "installed" });
  await click("Update");
  expect(server.ask).toHaveBeenLastCalledWith("/update", {
    body: { version: "2.0.1" },
  });
  await screen.findByText("Atom Studio 2.0.1 is installed");
  await screen.findByText(/opens again in the new version/);
});

test("where Studio cannot replace itself it says what to do", async () => {
  const by_hand = "download the new AppImage";
  show({ found: { ...found, by_hand }, later: false, windows: true });
  await screen.findByText(/To update, download the new AppImage/);
  expect(screen.queryByRole("button", { name: "Update" })).toBeNull();
  expect(screen.getByRole("link").getAttribute("href")).toMatch(/releases$/);
});

test("while it is installed it says what is done, and how far that is", async () => {
  show({ found, later: false, windows: true });
  let finish = (_: object) => {};
  let now: object | null = null;
  server.ask.mockImplementation((path: string) =>
    path === "/update/progress"
      ? Promise.resolve(now)
      : new Promise((done) => {
          finish = done;
        }),
  );
  await click("Update");
  const bar = () => screen.getByRole("progressbar");
  await waitFor(() =>
    expect(bar().getAttribute("aria-label")).toBe("Starting"),
  );
  now = { step: "Downloading Atom Studio 2.0.1", percent: 43 };
  await screen.findByText("43%", undefined, { timeout: 3000 });
  expect(bar().getAttribute("aria-valuenow")).toBe("43");
  now = { step: "Installing Atom Studio 2.0.1", percent: null };
  await screen.findByText("Installing Atom Studio 2.0.1…", undefined, {
    timeout: 3000,
  });
  expect(bar().getAttribute("aria-valuenow")).toBeNull();
  finish({ said: "" });
  await screen.findByText("Atom Studio 2.0.1 is installed");
  expect(screen.queryByRole("progressbar")).toBeNull();
});
