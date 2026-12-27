import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Graph } from "./graph";
import type { Design } from "./model";

vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    disconnect() {}
  },
);
afterEach(cleanup);

const EMPTY = {
  layout: { nodes: [], edges: [], width: 0, height: 0 },
  models: {},
} as unknown as Design;

it("takes Ctrl+F and / to its search, and leaves / to what is typed", () => {
  render(
    <>
      <input aria-label="Other" />
      <Graph
        design={EMPTY}
        show={{ built_in: false, generated: false }}
        onShow={() => {}}
        selected={null}
        onSelect={() => {}}
      />
    </>,
  );
  const search = screen.getByLabelText("Find a model or field");
  const other = screen.getByLabelText("Other");
  other.focus();
  fireEvent.keyDown(other, { key: "/" });
  expect(document.activeElement).toBe(other);
  // The browser's own search stays closed.
  expect(fireEvent.keyDown(other, { key: "f", ctrlKey: true })).toBe(false);
  expect(document.activeElement).toBe(search);
  search.blur();
  fireEvent.keyDown(document.body, { key: "/" });
  expect(document.activeElement).toBe(search);
});
