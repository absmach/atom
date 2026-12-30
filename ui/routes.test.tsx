import { readFileSync } from "node:fs";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import {
  createMemoryRouter,
  matchRoutes,
  type RouteObject,
  RouterProvider,
} from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NoCode, PageError } from "@/components/app-shell/page";
import { fetchPages, routes } from "@/routes";

/** The addresses in `file`, from the root, that people are sent to. */
function links(file: string, pattern: RegExp) {
  const text = readFileSync(file, "utf8");
  return [...text.matchAll(pattern)].map(([, path]) => path);
}

describe("the pages that emails and providers send people to", () => {
  it.each([
    ["crates/atom-core/src/config.rs", /public_url\(&?\w+, "([^"]+)"\)/g, 5],
    [".env.example", /_REDIRECT=https:\/\/[^/]+(\S+)/g, 5],
    ["docker-compose.yml", /_REDIRECT:-http:\/\/[^/]+([^}]+)\}/g, 8],
  ])("are there for the settings of %s", (file, pattern, count) => {
    const found = links(file, pattern).filter(
      // The API's own: opening it is all there is to verifying an address.
      (path) => path !== "/auth/email/verify",
    );
    expect(found).toHaveLength(count);
    for (const path of found) {
      const page = matchRoutes(routes, path, "/console")?.at(-1)?.route;
      expect(page?.path, path).not.toBe("*");
      expect(page?.path, path).toBeTruthy();
    }
  });
});

it("fetches each page once, however deep, whatever becomes of one", () => {
  const good = vi.fn(async () => ({}));
  const bad = vi.fn(async () => {
    throw new Error("offline");
  });
  fetchPages([
    { path: "a", lazy: bad },
    { path: "b", children: [{ path: "c", lazy: good }] },
  ]);
  expect(good).toHaveBeenCalledTimes(1);
  expect(bad).toHaveBeenCalledTimes(1);
});

describe("a page whose code does not come", () => {
  const reload = vi.fn();
  beforeEach(() => {
    reload.mockClear();
    vi.stubGlobal("location", { ...window.location, reload });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  function open(path: string) {
    const lazy = async () => {
      throw new NoCode("The page could not be loaded.");
    };
    const router = createMemoryRouter(
      [
        {
          ErrorBoundary: PageError,
          HydrateFallback: () => null,
          children: [
            { path: "/", element: <p>Home</p> },
            { path: "/gone", lazy },
          ],
        },
      ],
      { initialEntries: [path] },
    );
    render(<RouterProvider router={router} />);
    return router;
  }

  it("is loaded anew when someone goes to it", async () => {
    const router = open("/");
    await screen.findByText("Home");
    await act(() => router.navigate("/gone"));
    await waitFor(() => expect(reload).toHaveBeenCalledTimes(1));
  });

  it("says so when that did not help", async () => {
    open("/gone");
    await screen.findByText("The page could not be loaded.");
    expect(reload).not.toHaveBeenCalled();
  });
});

describe("a link opened in the console", () => {
  /** What Atom answers, and the requests with a body that it got. */
  let sent: [string, unknown][];
  let answers: Record<string, () => Response>;
  let session: boolean;

  beforeEach(() => {
    sent = [];
    session = false;
    answers = {};
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (init?.body) sent.push([path, JSON.parse(String(init.body))]);
      if (path === "/auth/session" && session)
        return Response.json({ session: { entityId: "e1" } });
      if (path === "/auth/public-config")
        return Response.json({
          self_registration_enabled: true,
          oauth_providers: ["google"],
          email_verification_required: true,
          dev_allow_unverified_email_login: false,
        });
      if (answers[path]) return answers[path]();
      return Response.json(
        { error: "missing authentication" },
        { status: 401 },
      );
    });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    sessionStorage.clear();
  });

  function open(path: string) {
    const page = routes[0] as RouteObject;
    // The console itself asks for much more than these pages do.
    const children = page.children?.filter((route) => route.path);
    const router = createMemoryRouter(
      [
        {
          Component: page.Component,
          children: [
            ...(children ?? []),
            { path: "home", element: <p>All there is</p> },
          ],
        },
      ],
      { initialEntries: [path] },
    );
    render(
      <StrictMode>
        <QueryClientProvider
          client={
            new QueryClient({ defaultOptions: { queries: { retry: false } } })
          }
        >
          <RouterProvider router={router} />
        </QueryClientProvider>
      </StrictMode>,
    );
    return router;
  }
  const ok = () => Response.json({ ok: true });

  it("asks for a link to choose a new password, from signing in", async () => {
    answers["/auth/password/reset/request"] = ok;
    open("/login");
    await userEvent.click(await screen.findByText("Forgot your password?"));
    await userEvent.type(await screen.findByLabelText("Email"), "ana@x.test");
    await userEvent.click(screen.getByRole("button", { name: /Send me/ }));
    expect(await screen.findByText("Check your email")).toBeVisible();
    expect(sent).toEqual([
      ["/auth/password/reset/request", { email: "ana@x.test" }],
    ]);
  });

  it("sets a new password with the link's token", async () => {
    answers["/auth/password/reset"] = ok;
    open("/reset-password?token=atomp_1");
    const [first, again] = [
      await screen.findByLabelText("New password"),
      screen.getByLabelText("Confirm password"),
    ];
    const submit = screen.getByRole("button", { name: "Change password" });
    await userEvent.type(first, "a new one");
    await userEvent.type(again, "another");
    await userEvent.click(submit);
    expect(await screen.findByText("Passwords do not match")).toBeVisible();
    await userEvent.clear(again);
    await userEvent.type(again, "a new one");
    await userEvent.click(submit);
    expect(await screen.findByText("Password changed")).toBeVisible();
    expect(sent).toEqual([
      ["/auth/password/reset", { token: "atomp_1", password: "a new one" }],
    ]);
  });

  it("says why an old link does not work, and where to have a new one", async () => {
    answers["/auth/password/reset"] = () =>
      Response.json({ error: "password reset token expired" }, { status: 400 });
    open("/reset-password?token=old");
    await userEvent.type(await screen.findByLabelText("New password"), "x");
    await userEvent.type(screen.getByLabelText("Confirm password"), "x");
    await userEvent.click(
      screen.getByRole("button", { name: "Change password" }),
    );
    expect(
      await screen.findByText("password reset token expired"),
    ).toBeVisible();
  });

  it("says when part of it is missing", async () => {
    open("/reset-password");
    expect(await screen.findByText("Ask for a new link")).toBeVisible();
  });

  it("changes an email only once the person says so", async () => {
    answers["/auth/email/change/confirm"] = ok;
    open("/confirm-email-change?token=atomc_1");
    const confirm = await screen.findByRole("button", {
      name: "Confirm email",
    });
    expect(sent).toEqual([]);
    await userEvent.click(confirm);
    expect(await screen.findByText("Email changed")).toBeVisible();
    expect(sent).toEqual([
      ["/auth/email/change/confirm", { token: "atomc_1" }],
    ]);
  });

  it("has someone invited sign in or register first, and come back", async () => {
    const link = "/invitations/accept?token=t1";
    const next = `next=${encodeURIComponent(link)}`;
    const router = open(link);
    const register = await screen.findByText("Create account");
    expect(router.state.location.search).toBe(`?${next}`);
    expect(register).toHaveAttribute("href", `/register?${next}`);
    await userEvent.click(register);
    expect(await screen.findByText("Sign in")).toHaveAttribute(
      "href",
      `/login?${next}`,
    );
  });

  it("lets someone signed in accept an invitation", async () => {
    session = true;
    answers["/invitations/accept"] = () => Response.json({ tenant_id: "t" });
    open("/invitations/accept?token=t1");
    await userEvent.click(await screen.findByText("Accept invitation"));
    expect(await screen.findByText("You have joined")).toBeVisible();
    expect(sent).toEqual([["/invitations/accept", { token: "t1" }]]);
  });

  describe("that asks to let an app in", () => {
    const link = "/oauth/authorize?client_id=c1&state=s%201&asked_at=5";
    const path = "/oauth/authorization";
    const question = {
      app: "Planner",
      host: null,
      returns_to: "app.example.com",
      scopes: ["openid", "read", "write"],
      fixed: ["openid"],
      name: "Bob",
      email: "bob@x.test",
      tenants: [],
      sign_in_again: false,
    };
    const assign = vi.fn();
    beforeEach(() => {
      assign.mockClear();
      session = true;
      vi.stubGlobal("location", { ...window.location, assign });
    });

    function asks(answer: object, status = 200) {
      answers[`${path}?client_id=c1&state=s+1&asked_at=5`] = () =>
        Response.json(answer, { status });
      answers[path] = () => Response.json({ redirect_to: "https://back" });
    }

    it("sends what is left of it, and the person on", async () => {
      asks(question);
      open(link);
      expect(await screen.findByText(/Planner wants/)).toBeVisible();
      expect(screen.queryByText(/Nobody here has checked/)).toBeNull();
      expect(screen.getByLabelText(/which account is yours/)).toBeDisabled();
      // Changing includes seeing: that goes only once changing has.
      const see = screen.getByLabelText("See everything you may see");
      expect(see).toBeChecked();
      expect(see).toBeDisabled();
      await userEvent.click(screen.getByLabelText(/change it where you may/));
      expect(see).toBeEnabled();
      await userEvent.click(screen.getByRole("button", { name: "Allow" }));
      await waitFor(() => expect(assign).toHaveBeenCalledWith("https://back"));
      const query = "client_id=c1&state=s+1&asked_at=5";
      const scopes = ["openid", "read"];
      expect(sent).toEqual([
        [path, { query, allow: true, scopes, tenant_id: null }],
      ]);
    });

    it("says no, and whose app it is when nobody checked it", async () => {
      asks({ ...question, host: "agent.example", returns_to: "127.0.0.1" });
      open(link);
      expect(await screen.findByText("agent.example")).toBeVisible();
      expect(screen.getByText("a program on this device")).toBeVisible();
      await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(assign).toHaveBeenCalledWith("https://back"));
      expect(sent[0]?.[1]).toMatchObject({ allow: false });
    });

    it("goes on without asking when Atom says so", async () => {
      asks({ redirect_to: "https://back?code=1" });
      open(link);
      await waitFor(() =>
        expect(assign).toHaveBeenCalledWith("https://back?code=1"),
      );
    });

    it("has the person sign in, or sign in again, and come back", async () => {
      session = false;
      const back = `next=${encodeURIComponent("/oauth/authorize?client_id=c1&state=s+1&asked_at=5")}`;
      const first = open(link);
      await screen.findByText("Create account");
      expect(first.state.location.search).toBe(`?${back}`);
      cleanup();
      session = true;
      asks({ ...question, sign_in_again: true });
      const again = open(link);
      await screen.findByText("Create account");
      expect(again.state.location.search).toBe(`?reauth=1&${back}`);
    });

    it("says what is wrong with the request", async () => {
      asks({ error: "there is no such app here" }, 400);
      open(link);
      expect(
        await screen.findByText("there is no such app here"),
      ).toBeVisible();
      expect(assign).not.toHaveBeenCalled();
    });
  });

  it("ends a sign-in with a provider where it began, once", async () => {
    answers["/auth/oauth/exchange"] = ok;
    sessionStorage.setItem("atom-provider-sign-in", "mine");
    const router = open("/auth/callback?code=c1&return_to=%2Fhome");
    expect(await screen.findByText("All there is")).toBeVisible();
    expect(router.state.location.pathname).toBe("/home");
    expect(sent).toEqual([
      ["/auth/oauth/exchange", { code: "c1", client_state: "mine" }],
    ]);
  });

  it("does not take a code that another browser asked for", async () => {
    open("/auth/callback?code=theirs");
    expect(await screen.findByText(/began in another window/)).toBeVisible();
    await waitFor(() => expect(sent).toEqual([]));
  });

  it("says why a provider refused", async () => {
    open("/auth/callback?error=Sign-in+failed.");
    expect(await screen.findByText("Sign-in failed.")).toBeVisible();
  });
});
