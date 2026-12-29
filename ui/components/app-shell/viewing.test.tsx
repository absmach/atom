import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ViewAs } from "@/components/entities/view-as";
import { ViewingBar, ViewingEnded } from "./viewing-bar";

const mocks = vi.hoisted(() => ({
  session: { entityId: "ada", canViewAs: true },
  viewAs: vi.fn(),
  stopViewing: vi.fn(),
}));
vi.mock("@/components/app-shell/console", () => ({
  useCaller: () => ({ session: mocks.session }),
}));
vi.mock("@/lib/auth/session", () => mocks);

beforeEach(() => {
  mocks.session = { entityId: "ada", canViewAs: true };
  mocks.viewAs.mockReset().mockResolvedValue(undefined);
  mocks.stopViewing.mockReset().mockResolvedValue(undefined);
});
afterEach(cleanup);

it("asks a superadmin for the reason, and says why Atom refuses", async () => {
  mocks.viewAs.mockRejectedValueOnce(new Error("no such active person"));
  render(<ViewAs id="bob" name="Bob" />);
  await userEvent.click(screen.getByRole("button", { name: "View as" }));
  const start = () => screen.getByRole("button", { name: "View as Bob" });
  expect((start() as HTMLButtonElement).disabled).toBe(true);
  await userEvent.type(screen.getByLabelText("Reason"), "ticket 7");
  await userEvent.click(start());
  expect((await screen.findByRole("alert")).textContent).toBe(
    "no such active person",
  );
  await userEvent.click(start());
  expect(mocks.viewAs).toHaveBeenLastCalledWith("bob", "ticket 7");
});

it("is offered to nobody else, and not for oneself", () => {
  const { container, rerender } = render(<ViewAs id="ada" name="Ada" />);
  expect(container.textContent).toBe("");
  mocks.session = { entityId: "ada", canViewAs: false };
  rerender(<ViewAs id="bob" name="Bob" />);
  expect(container.textContent).toBe("");
});

it("says who is viewed and for how long, and stops", async () => {
  const until = new Date(Date.now() + 11.5 * 60_000).toISOString();
  render(<ViewingBar name="Bob" until={until} />);
  expect(screen.getByRole("region", { name: "Viewing" }).textContent).toContain(
    "Viewing as Bob, read only · 12 min left",
  );
  await userEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(mocks.stopViewing).toHaveBeenCalledOnce();
});

it("goes on as the superadmin only when they say so", async () => {
  render(<ViewingEnded />);
  expect(mocks.stopViewing).not.toHaveBeenCalled();
  await userEvent.click(
    screen.getByRole("button", { name: "Go on as yourself" }),
  );
  expect(mocks.stopViewing).toHaveBeenCalledOnce();
});
