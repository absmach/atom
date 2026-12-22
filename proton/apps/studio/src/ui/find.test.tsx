import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Find } from "./find";

vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
);
Element.prototype.scrollIntoView = () => {};
afterEach(cleanup);

const SCREENS = [
  { key: "new-doc", title: "New document" },
  { key: "docs", title: "Documents" },
  { key: "doc", title: "Document" },
  { key: "teams", title: "Teams" },
];
const names = () => screen.queryAllByRole("option").map((o) => o.textContent);

it("goes to the screen whose name is typed, by the keyboard alone", async () => {
  const found = vi.fn();
  render(<Find screens={SCREENS} selected="doc" onFind={found} />);
  fireEvent.keyDown(document.body, { key: "f", ctrlKey: true });
  const field = await screen.findByPlaceholderText("Find a screen");
  expect(names()).toHaveLength(4);
  fireEvent.change(field, { target: { value: "doc" } });
  // Those that begin with it come first.
  await vi.waitFor(() =>
    expect(names()).toEqual(["Documents", "Document", "New document"]),
  );
  fireEvent.change(field, { target: { value: "document NEW" } });
  await vi.waitFor(() => expect(names()).toEqual(["New document"]));
  fireEvent.keyDown(field, { key: "Enter" });
  await vi.waitFor(() => expect(found).toHaveBeenCalledWith("new-doc"));
  expect(screen.queryByPlaceholderText("Find a screen")).toBeNull();
});

it("says when no screen has the name, and leaves / to what is typed", async () => {
  const found = vi.fn();
  render(
    <>
      <input aria-label="Other" />
      <Find screens={SCREENS} selected={null} onFind={found} />
    </>,
  );
  fireEvent.keyDown(screen.getByLabelText("Other"), { key: "/" });
  expect(screen.queryByPlaceholderText("Find a screen")).toBeNull();
  fireEvent.keyDown(document.body, { key: "/" });
  const field = await screen.findByPlaceholderText("Find a screen");
  fireEvent.change(field, { target: { value: "invoice" } });
  await screen.findByText("No screen has that name");
  fireEvent.keyDown(field, { key: "Escape" });
  await vi.waitFor(() =>
    expect(screen.queryByPlaceholderText("Find a screen")).toBeNull(),
  );
  expect(found).not.toHaveBeenCalled();
});
