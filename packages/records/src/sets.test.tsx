import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { RecordsProvider, recordsOver } from "./client";
import type { AppModel } from "./model";
import { Sets } from "./sets";

const version = {
  name: "version",
  type: "int",
  optional: false,
  tenant: false,
  required: false,
  kept: true,
  revision: true,
};
const model: AppModel = {
  name: "Note",
  built_in: false,
  principal: false,
  atoms_own: false,
  in_tenant: true,
  fields: [version],
  sets: [{ name: "readers", target: "Human" }],
};

afterEach(cleanup);

/** Three readers in pages of two, of whom the caller may read the first. */
function show(may: { read: boolean; update: boolean }) {
  const sent: { path: string; body: Record<string, unknown> | null }[] = [];
  const client = recordsOver("test", "t1", async (path, init) => {
    const body = init.body ? JSON.parse(String(init.body)) : null;
    sent.push({ path, body });
    if (path === "list")
      return Response.json({ items: [{ id: "h1", name: "Ada" }] });
    if (path === "members") return Response.json({ id: "n1", revision: 8 });
    return Response.json(
      path.includes("after=h2")
        ? { items: [{ id: "h3" }], next: null }
        : { items: [{ id: "h1" }, { id: "h2" }], next: "h2" },
    );
  });
  const access = {
    found: true,
    actions: [],
    fields: [{ name: "readers", ...may }],
  };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RecordsProvider value={client}>
        <Sets
          model={model}
          models={[model]}
          record={{ id: "n1", version: 7 }}
          access={access}
        />
      </RecordsProvider>
    </QueryClientProvider>,
  );
  return sent;
}

it("names who is in a set, page by page, and takes one out", async () => {
  const user = userEvent.setup();
  const sent = show({ read: true, update: true });
  await screen.findByText("Ada");
  // One whom the caller may not read is in the set all the same.
  expect(screen.getByText("h2")).toBeTruthy();
  expect(sent.map((s) => s.path)).toEqual([
    "members?model=Note&id=n1&field=readers&limit=50&tenant_id=t1",
    "list",
  ]);
  expect(sent[1].body).toMatchObject({
    model: "Human",
    filters: [{ field: "id", op: "in", values: ["h1", "h2"] }],
  });
  await user.click(screen.getByRole("button", { name: "Show more" }));
  await screen.findByText("h3");
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "Take out Ada" }));
  await waitFor(() =>
    expect(sent.find((s) => s.path === "members")?.body).toEqual({
      tenant_id: "t1",
      model: "Note",
      id: "n1",
      expected_revision: 7,
      field: "readers",
      member: "h1",
      remove: true,
    }),
  );
});

it("offers only what the caller may do", async () => {
  show({ read: true, update: false });
  await screen.findByText("Ada");
  expect(screen.queryByRole("button", { name: /Take out|Add/ })).toBeNull();
  cleanup();
  const asked = show({ read: false, update: true });
  expect(screen.getByRole("button", { name: "Add" })).toBeTruthy();
  expect(asked).toEqual([]);
  cleanup();
  show({ read: false, update: false });
  expect(screen.queryByRole("region")).toBeNull();
});
