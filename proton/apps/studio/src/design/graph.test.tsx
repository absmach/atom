import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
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

it("opens what is typed once the typing rests, or at Enter", () => {
  vi.useFakeTimers();
  try {
    const models = Object.fromEntries(
      ["Device", "DeviceType", "Group"].map((name) => [
        name,
        { name, fields: {} },
      ]),
    );
    const onSelect = vi.fn();
    render(
      <Graph
        design={{ ...EMPTY, models } as unknown as Design}
        show={{ built_in: true, generated: true }}
        onShow={() => {}}
        selected={null}
        onSelect={onSelect}
      />,
    );
    const search = screen.getByLabelText("Find a model or field");
    const type = (value: string) =>
      fireEvent.change(search, { target: { value } });
    const rest = () => act(() => vi.runAllTimers());

    type("g");
    act(() => vi.advanceTimersByTime(100));
    type("de");
    screen.getByText("1 of 2");
    expect(onSelect).not.toHaveBeenCalled();
    rest();
    expect(onSelect.mock.calls).toEqual([["Device"]]);

    // Enter goes on from what is open, and to the first before that.
    fireEvent.keyDown(search, { key: "Enter" });
    expect(onSelect).toHaveBeenLastCalledWith("DeviceType");
    type("gr");
    fireEvent.keyDown(search, { key: "Enter" });
    expect(onSelect).toHaveBeenLastCalledWith("Group");
    rest();
    expect(onSelect).toHaveBeenCalledTimes(3);

    // Escape closes the card: nothing opens after it.
    type("dev");
    fireEvent.keyDown(search, { key: "Escape" });
    rest();
    expect(onSelect).toHaveBeenCalledTimes(3);
  } finally {
    vi.useRealTimers();
  }
});
