import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Pane, PaneKeeperContext, type PaneView } from "./pane";

afterEach(cleanup);

function show(view: PaneView = {}, side: "left" | "right" = "left") {
  const keep = vi.fn();
  render(
    <PaneKeeperContext value={{ load: () => view, keep }}>
      <Pane name="a" label="A" side={side} width={240} least={180} most={600}>
        text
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
