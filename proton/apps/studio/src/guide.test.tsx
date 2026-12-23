import { NavigationProvider } from "@atom/ui/navigation";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Guide, inGuide } from "./guide";

const page = (slug: string, section: string, title: string, body: string) => ({
  slug,
  section,
  title,
  about: "",
  body,
  places: [{ heading: "Conditions", line: "&& needs both sides" }],
});
const PAGES = [
  page("guide/overview", "Start here", "What Atom does", "Hello"),
  page(
    "guide/cedar",
    "Models and Cedar",
    "Read Cedar rules",
    `## Conditions

> **Note** Mind this.

![A board](/shots/studio.webp) and ![elsewhere](https://example.com/a.png)

<details>
<summary>What the context holds</summary>

| Name | Value |
|---|---|
| now | the time |

</details>

## \`Actions\`

See [sharing](/guide/tenants#share-one-record).`,
  ),
];

vi.mock("./server", () => ({
  ask: async (path: string) =>
    path.endsWith("query=") ? PAGES : PAGES.slice(1),
}));

const show = (search: string) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NavigationProvider
        value={{
          Link: ({ scroll: _, replace: __, ...link }) => <a {...link} />,
          pathname: "/guide",
          search: new URLSearchParams(search),
          navigate: vi.fn(),
        }}
      >
        <Guide />
      </NavigationProvider>
    </QueryClientProvider>,
  );

describe("the guide", () => {
  afterEach(cleanup);

  it("draws tables in parts that open, headings to link to, and its own pictures only", async () => {
    const { container } = show("page=guide/cedar");
    const fold = await screen.findByText("What the context holds");
    expect(fold.closest("details")?.querySelector("table")).toBeTruthy();
    expect(container.querySelector("h2#conditions")).toBeTruthy();
    expect(container.querySelector("h2#actions")).toBeTruthy();
    expect(container.textContent).not.toContain("<details>");
    expect(screen.getByAltText("A board")).toBeTruthy();
    expect(container.querySelector('img[src^="https:"]')).toBeNull();
    expect(
      screen.getByRole("link", { name: "sharing" }).getAttribute("href"),
    ).toBe("/guide?page=guide/tenants&at=share-one-record");
    const on = screen.getByRole("navigation", { name: "On this page" });
    expect(
      within(on)
        .getAllByRole("link")
        .map((a) => a.textContent),
    ).toEqual(["Conditions", "Actions"]);
  });

  it("groups the pages, and a search leads to the place", async () => {
    show("");
    expect(
      await screen.findByRole("region", { name: "Models and Cedar" }),
    ).toBeTruthy();
    await userEvent.type(
      screen.getByRole("searchbox", { name: "Search the guide" }),
      "both sides",
    );
    const place = await screen.findByText("&& needs both sides");
    expect(place.closest("a")?.getAttribute("href")).toBe(
      "/guide?page=guide/cedar&at=conditions",
    );
  });

  it("knows which links it can follow", () => {
    expect(inGuide("/quickstart")).toBe("/guide?page=quickstart");
    expect(inGuide("https://cedarpolicy.com")).toBe("https://cedarpolicy.com");
    expect(inGuide("/architecture/proton")).toBeNull();
  });
});
