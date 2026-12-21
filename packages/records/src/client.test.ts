import { expect, it } from "vitest";
import { listQuery, recordsOver } from "./client";

it("keeps concurrent lists and cache keys in their own workspace", async () => {
  const seen: unknown[] = [];
  const send = async (_: string, init: RequestInit) => {
    seen.push(JSON.parse(String(init.body)));
    return Response.json({ items: [], total: 0 });
  };
  const queries = ["a", "b", null].map((id) =>
    listQuery(recordsOver("test", id, send), "Order"),
  );
  await Promise.all(
    queries.map((q) => q.queryFn({ signal: new AbortController().signal })),
  );
  expect(seen).toEqual(queries.map((q) => q.queryKey[2]));
  expect(seen).toEqual([
    { model: "Order", total: true, tenant_id: "a" },
    { model: "Order", total: true, tenant_id: "b" },
    { model: "Order", total: true },
  ]);
});
