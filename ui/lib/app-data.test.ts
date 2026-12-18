import { expect, it, vi } from "vitest";
import { appDataClient } from "./app-data";

it("keeps concurrent lists and cache keys in their own workspace", async () => {
  const seen: unknown[] = [];
  vi.stubGlobal("fetch", async (_: string, init: RequestInit) => {
    seen.push(JSON.parse(String(init.body)));
    return Response.json({ items: [], total: 0 });
  });
  try {
    const queries = ["a", "b", null].map((id) =>
      appDataClient(id).list("Order"),
    );
    await Promise.all(
      queries.map((q) => q.queryFn({ signal: new AbortController().signal })),
    );
    expect(seen).toEqual(queries.map((q) => q.queryKey[1]));
    expect(seen).toEqual([
      { model: "Order", total: true, tenant_id: "a" },
      { model: "Order", total: true, tenant_id: "b" },
      { model: "Order", total: true },
    ]);
  } finally {
    vi.unstubAllGlobals();
  }
});
