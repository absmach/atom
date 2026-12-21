import { expect, it } from "vitest";
import { parseNews } from "./server";

it("reads whole messages and keeps the start of the next", () => {
  const read = parseNews(
    ': still here\n\ndata: {"what":"run","more":null}\n\ndata: {"wh',
  );
  expect(read.news).toEqual([{ what: "run", more: null }]);
  expect(read.rest).toBe('data: {"wh');
});
