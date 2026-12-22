import { describe, expect, it } from "vitest";
import { ruled } from "./project";

describe("project news", () => {
  it("makes old what the access rules shape, and not the tables", () => {
    expect(ruled(["database-query", "c", "access", { model: "Note" }])).toBe(
      true,
    );
    const as = { as: { caller: "u1", tenant: null } };
    expect(ruled(["database-query", "c", "SELECT 1", as])).toBe(true);
    expect(ruled(["database-query", "c", "SELECT 1", {}])).toBe(false);
    expect(ruled(["database-seen", "c", "SELECT count(*)", as])).toBe(true);
    expect(ruled(["database-incoming", "c", "SELECT 1", as])).toBe(true);
    expect(ruled(["database-query", "c", "records", "note"])).toBe(false);
    expect(ruled(["database", "c", "access"])).toBe(false);
  });
});
