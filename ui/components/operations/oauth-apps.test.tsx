import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { OAuthApps } from "@/components/operations/oauth-apps";

const client = vi.hoisted(() => vi.fn());
vi.mock("@/lib/graphql/client", () => ({ graphqlClient: client }));

const shop = {
  id: "1",
  clientId: "atom_c_1",
  name: "Shop",
  redirectUris: ["https://shop.test/back"],
  confidential: true,
  fromDocument: false,
  people: 3,
};
const agent = {
  ...shop,
  id: "2",
  clientId: "https://agent.test/client.json",
  name: "Agent",
  confidential: false,
  fromDocument: true,
};

beforeEach(() => {
  // Radix measures what jsdom does not lay out.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  client.mockReset();
  client.mockImplementation(async ({ query, variables }) => {
    if (query.startsWith("query")) {
      const items = [shop, agent].slice(variables.offset, variables.offset + 1);
      return { oauthClients: { items, total: 2 } };
    }
    if (query.includes("made:"))
      return { made: { client: shop, clientSecret: "atom_cs_1" } };
    return {};
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function open() {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <OAuthApps />
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

/** What was sent to change something. */
function sent() {
  return client.mock.calls
    .map(([request]) => request)
    .filter(({ query }) => query.startsWith("mutation"))
    .map(({ variables }) => variables);
}

it("registers an app and shows its secret once", async () => {
  const user = open();
  await user.click(await screen.findByText("Register an app"));
  const register = screen.getByRole("button", { name: "Register" });
  expect(register).toBeDisabled();
  await user.type(screen.getByLabelText("Name"), "Shop");
  await user.type(
    screen.getByLabelText("Redirect addresses"),
    "https://shop.test/back{Enter}https://shop.test/other",
  );
  await user.click(register);
  expect(await screen.findByText("atom_cs_1")).toBeVisible();
  const redirectUris = ["https://shop.test/back", "https://shop.test/other"];
  expect(sent()).toEqual([
    { input: { name: "Shop", redirectUris, confidential: true } },
  ]);
  await user.click(screen.getByRole("button", { name: "Done" }));
  await waitFor(() => expect(screen.queryByText("atom_cs_1")).toBeNull());
});

it("removes an app only once that is confirmed", async () => {
  const user = open();
  await user.click(await screen.findByLabelText("Change Shop"));
  await user.click(await screen.findByText("Remove"));
  expect(await screen.findByText("Remove Shop?")).toBeVisible();
  expect(sent()).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Remove" }));
  await waitFor(() => expect(sent()).toEqual([{ id: "1" }]));
});

it("only lets an app that nobody registered here be removed", async () => {
  const user = open();
  await user.click(await screen.findByRole("button", { name: "Show more" }));
  await user.click(await screen.findByLabelText("Change Agent"));
  expect(await screen.findByText("Remove")).toBeVisible();
  expect(screen.queryByText("Edit")).toBeNull();
  expect(screen.queryByText("New secret")).toBeNull();
  expect(screen.queryByText("Show more")).toBeNull();
});
