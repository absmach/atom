import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Pane, PaneButtons, PaneKeeperContext, type PaneView } from "./pane";

afterEach(cleanup);

function show(
  view: PaneView = {},
  side: "left" | "right" = "left",
  onHide?: () => void,
) {
  const keep = vi.fn();
  render(
    <PaneKeeperContext value={{ load: () => view, keep }}>
      <Pane
        name="a"
        label="A"
        side={side}
        width={240}
        least={180}
        most={600}
        onHide={onHide}
      >
        <PaneButtons />
      </Pane>
    </PaneKeeperContext>,
  );
  return { keep, edge: screen.getByRole("separator", { name: "Width of A" }) };
}
const width = () => screen.getByRole("separator").getAttribute("aria-valuenow");

it("is as wide as it was left, else as wide as it starts", () => {
  show();
  expect(width()).toBe("240");
  cleanup();
  show({ width: 300 });
  expect(width()).toBe("300");
});

it("grows away from its side, within what it may be", () => {
  const { keep, edge } = show();
  fireEvent.keyDown(edge, { key: "ArrowRight" });
  expect(keep).toHaveBeenLastCalledWith("a", { width: 260 });
  for (let i = 0; i < 9; i++) fireEvent.keyDown(edge, { key: "ArrowLeft" });
  expect(keep).toHaveBeenLastCalledWith("a", { width: 180 });
  cleanup();
  const right = show({ width: 590 }, "right");
  fireEvent.keyDown(right.edge, { key: "ArrowLeft" });
  // The window is 1024 wide, and the rest of it keeps 480.
  expect(right.keep).toHaveBeenLastCalledWith("a", { width: 544 });
});

it("moves to the other side, with its width", () => {
  const { keep, edge } = show({ width: 300 });
  const before = screen.getByLabelText("A");
  fireEvent.click(screen.getByRole("button", { name: "Move to the right" }));
  expect(keep).toHaveBeenLastCalledWith("a", { width: 300, side: "right" });
  expect(screen.getByLabelText("A")).toBe(before);
  fireEvent.keyDown(edge, { key: "ArrowLeft" });
  expect(keep).toHaveBeenLastCalledWith("a", { width: 320, side: "right" });
  screen.getByRole("button", { name: "Move to the left" });
});

it("is hidden from its corner, where the page can show it again", () => {
  show();
  expect(screen.queryByRole("button", { name: "Hide A" })).toBeNull();
  cleanup();
  const hide = vi.fn();
  show({}, "right", hide);
  fireEvent.click(screen.getByRole("button", { name: "Hide A" }));
  expect(hide).toHaveBeenCalledOnce();
});
