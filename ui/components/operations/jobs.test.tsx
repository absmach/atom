import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Jobs } from "@/components/operations/jobs";

const fetched = vi.hoisted(() => vi.fn());
vi.mock("@/lib/auth/session", () => ({ atomFetch: fetched }));

const waits = {
  job: "sweep",
  declared: true,
  operation: "Shop.sweep",
  tenant_id: null,
  id: null,
  state: "waiting",
  due_at: "2027-01-02T02:00:00Z",
  attempts: 0,
  error: null,
};
const failed = {
  ...waits,
  job: "release",
  operation: "Hold.release",
  id: "018f0000-0000-7000-8000-000000000001",
  state: "failed",
  attempts: 12,
  error: "Item must have `stock >= 0`",
};
const gone = {
  ...failed,
  job: "old",
  declared: false,
  operation: null,
  attempts: 1,
  error: null,
};

// Nobody has taken it yet.
const taken = {
  ...failed,
  job: "print",
  operation: null,
  state: "waiting",
  due_at: "2026-01-02T02:00:00Z",
  attempts: 0,
  error: null,
};

let all = [failed, gone, waits, taken];

beforeEach(() => {
  all = [failed, gone, waits, taken];
  // Radix measures what jsdom does not lay out.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  fetched.mockReset();
  fetched.mockImplementation(async (path: string) => {
    if (path === "/app/jobs/retry") {
      all = [gone, waits];
      return new Response(null, { status: 204 });
    }
    const only = path.includes("failed=true");
    const items = all.filter((of) => !only || of.state === "failed");
    return Response.json({ items });
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function open() {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Jobs />
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

it("says why a job failed and runs it again", async () => {
  const user = open();
  expect(await screen.findByText(/stock >= 0/)).toBeVisible();
  expect(screen.getByText("12 attempts")).toBeVisible();
  // One that the app no longer declares cannot run.
  expect(screen.queryByLabelText("Run old again")).toBeNull();
  await user.click(screen.getByLabelText("Run release again"));
  await waitFor(() => expect(screen.queryByText("release")).toBeNull());
  const sent = fetched.mock.calls.filter(([path]) => path.endsWith("retry"));
  expect(sent.map(([, init]) => JSON.parse(init.body))).toEqual([
    { job: "release", id: failed.id },
  ]);
});

it("shows the work of the app's own server", async () => {
  open();
  const row = (await screen.findByText("print")).closest("tr");
  expect(row).toHaveTextContent("For a server of the app's own");
  expect(row).toHaveTextContent("waiting since");
});

it("shows only those that failed", async () => {
  const user = open();
  expect(await screen.findByText("sweep")).toBeVisible();
  await user.click(screen.getByLabelText("Only failed"));
  await waitFor(() => expect(screen.queryByText("sweep")).toBeNull());
  expect(screen.getByText("release")).toBeVisible();
});

it("says what Atom answered to who may not see them", async () => {
  fetched.mockResolvedValue(
    Response.json({ error: "forbidden" }, { status: 403 }),
  );
  open();
  expect(await screen.findByText("forbidden")).toBeVisible();
});
