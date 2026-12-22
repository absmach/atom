import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SqlEditor } from "./sql-editor";

const catalog = { dialect: "sqlite" as const, items: [] };

describe("SqlEditor", () => {
  afterEach(cleanup);

  it("runs on Ctrl + Enter what it was last given to run, and adds no line", async () => {
    const [before, now, change] = [vi.fn(), vi.fn(), vi.fn()];
    const show = (onRun: () => void) => (
      <SqlEditor
        value="SELECT 1"
        onChange={change}
        onRun={onRun}
        catalog={catalog}
      />
    );
    const { rerender } = render(show(before));
    rerender(show(now));
    const editor = await screen.findByLabelText("SQL");
    editor.focus();
    fireEvent.keyDown(editor, { key: "Enter", code: "Enter", ctrlKey: true });
    expect(now).toHaveBeenCalledOnce();
    expect(before).not.toHaveBeenCalled();
    expect(change).not.toHaveBeenCalled();
  });
});
