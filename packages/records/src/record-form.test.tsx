import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { RecordsProvider, recordsOver } from "./client";
import {
  type AppField,
  type AppModel,
  type AppRecord,
  writtenOf,
} from "./model";
import { EditRecord } from "./record-form";

const field = (name: string, type = "text", more: Partial<AppField> = {}) => ({
  name,
  type,
  optional: false,
  tenant: false,
  required: true,
  kept: false,
  ...more,
});

const model: AppModel = {
  name: "Note",
  built_in: false,
  principal: false,
  atoms_own: false,
  in_tenant: true,
  fields: [
    field("title"),
    field("body"),
    field("secret"),
    field("madeAt", "timestamp", { kept: true }),
  ],
};

afterEach(cleanup);

function edit(now: AppRecord, of = model, race?: AppRecord) {
  const sent: Record<string, unknown>[] = [];
  const done = vi.fn();
  const client = recordsOver("test", "t1", async (path, init) => {
    if (path === "list") return Response.json({ items: [now], total: 1 });
    sent.push(JSON.parse(String(init.body)));
    if (race && sent.length === 1) {
      now = race;
      return Response.json({ error: "it moved", revision: 3 }, { status: 409 });
    }
    return Response.json({ id: "n1" });
  });
  const may = (name: string, update: boolean) => ({ name, read: true, update });
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RecordsProvider value={client}>
        <EditRecord
          model={of}
          models={[of]}
          record={{ id: "n1", title: "One", body: "Text", secret: "x" }}
          access={{
            found: true,
            actions: [],
            fields: [
              may("title", true),
              may("body", true),
              may("secret", false),
              may("madeAt", true),
            ],
          }}
          onDone={done}
        />
      </RecordsProvider>
    </QueryClientProvider>,
  );
  return { sent, done };
}

it("offers what the caller may change, and sends only what they did", async () => {
  const { sent, done } = edit({
    id: "n1",
    title: "One",
    body: "Text",
    secret: "x",
  });
  expect(screen.queryByLabelText("Secret")).toBeNull();
  expect(screen.queryByLabelText("Made at")).toBeNull();
  await userEvent.type(screen.getByLabelText("Title"), " more");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(done).toHaveBeenCalled());
  expect(sent).toEqual([
    {
      model: "Note",
      id: "n1",
      tenant_id: "t1",
      values: { title: "One more" },
    },
  ]);
});

it("does not write over another's change without saying so", async () => {
  const { sent } = edit({ id: "n1", title: "Theirs", body: "New" });
  await userEvent.type(screen.getByLabelText("Title"), "!");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await screen.findByText(/Someone changed this record/);
  expect(sent).toEqual([]);
  expect(screen.getByLabelText("Body")).toHaveProperty("value", "New");
  await userEvent.click(screen.getByRole("button", { name: "Save anyway" }));
  await waitFor(() => expect(sent).toHaveLength(1));
  expect(sent[0].values).toEqual({ title: "One!" });
});

it("does not offer a field that is set once and has its value", () => {
  const done = field("title", "text", { optional: true, once: true });
  edit({ id: "n1" }, { ...model, fields: [done, field("body")] });
  expect(screen.queryByLabelText("Title")).toBeNull();
  expect(screen.queryByLabelText("Body")).not.toBeNull();
});

it("shows a change that came between the reading and the saving", async () => {
  const version = field("version", "bigint", { kept: true, revision: true });
  const counted = { ...model, fields: [...model.fields, version] };
  const read = { id: "n1", title: "One", body: "Text", version: 2 };
  const theirs = { ...read, title: "Theirs", version: 3 };
  const { sent } = edit(read, counted, theirs);
  await userEvent.type(screen.getByLabelText("Title"), "!");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await screen.findByText(/Someone changed this record/);
  await userEvent.click(screen.getByRole("button", { name: "Save anyway" }));
  await waitFor(() => expect(sent).toHaveLength(2));
  expect(sent.map((s) => s.expected_revision)).toEqual([2, 3]);
});

it("sends each value as its field takes it", () => {
  expect(writtenOf(field("n", "money"), "900")).toBe(900);
  expect(writtenOf(field("b", "bool"), "false")).toBe(false);
  expect(writtenOf(field("t", "text", { optional: true }), "")).toBeNull();
  expect(writtenOf(field("t"), "")).toBe("");
  expect(() => writtenOf(field("n", "int"), "1.5")).toThrow(/whole/);
  expect(writtenOf(field("j", "json"), '{"a": [1.5]}')).toEqual({ a: [1.5] });
  expect(() => writtenOf(field("j", "json"), "{")).toThrow(/JSON/);
  expect(() => writtenOf(field("r", "ref"), "")).toThrow(/needs a value/);
});
