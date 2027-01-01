import { createBrowserRouter, Navigate, type RouteObject } from "react-router";
import { Console } from "@/components/app-shell/console";
import { NoCode, Page, PageError } from "@/components/app-shell/page";
import { NotFound } from "@/components/load-problem";

type PageModule = { default: React.ComponentType };

/** A page of its own chunk, named `title` in the browser's tab. */
function page(
  path: string,
  title: string,
  load: () => Promise<PageModule>,
): RouteObject {
  return {
    path,
    handle: { title },
    lazy: async () => {
      const module = await load().catch((cause) => {
        throw new NoCode("The page could not be loaded.", { cause });
      });
      return { Component: module.default };
    },
  };
}

export const routes: RouteObject[] = [
  {
    Component: Page,
    ErrorBoundary: PageError,
    HydrateFallback: () => null,
    children: [
      page("login", "Sign In", () => import("@/pages/login")),
      page("register", "Create Account", () => import("@/pages/register")),
      page(
        "forgot-password",
        "Forgot Password",
        () => import("@/pages/forgot-password"),
      ),
      page(
        "reset-password",
        "New Password",
        () => import("@/pages/reset-password"),
      ),
      page(
        "confirm-email-change",
        "Confirm Email",
        () => import("@/pages/confirm-email-change"),
      ),
      page(
        "invitations/accept",
        "Invitation",
        () => import("@/pages/accept-invitation"),
      ),
      page(
        "oauth/authorize",
        "Connect an App",
        () => import("@/pages/oauth-authorize"),
      ),
      page(
        "auth/callback",
        "Sign In",
        () => import("@/pages/provider-sign-in"),
      ),
      {
        Component: Console,
        children: [
          {
            ErrorBoundary: PageError,
            children: [
              { index: true, element: <Navigate to="/home" replace /> },
              page("home", "Home", () => import("@/pages/home")),
              page("tenants", "Tenants", () => import("@/pages/tenants")),
              page(
                "tenants/:id/certificates",
                "Tenant Certificates",
                () => import("@/pages/tenant-certificates"),
              ),
              page("data", "Data", () => import("@/pages/app-data")),
              page("database", "Database", () => import("@/pages/database")),
              page("access", "Access", () => import("@/pages/access")),
              page("entities", "People", () => import("@/pages/entities")),
              page("audit", "Audit Logs", () => import("@/pages/audit")),
              page(
                "operations/health",
                "System Health",
                () => import("@/pages/system-health"),
              ),
              page("operations/jobs", "Jobs", () => import("@/pages/jobs")),
              page(
                "operations/signing-keys",
                "Signing Keys",
                () => import("@/pages/signing-keys"),
              ),
              page(
                "operations/apps",
                "Sign-in Apps",
                () => import("@/pages/oauth-apps"),
              ),
              page(
                "pki/authorities",
                "PKI Authorities",
                () => import("@/pages/pki-authorities"),
              ),
              page(
                "pki/authorities/:id",
                "PKI Authority",
                () => import("@/pages/pki-authority"),
              ),
              page(
                "pki/certificates",
                "PKI Certificates",
                () => import("@/pages/pki-certificates"),
              ),
              page(
                "pki/certificates/:credentialId",
                "PKI Certificate",
                () => import("@/pages/pki-certificate"),
              ),
              page(
                "pki/actions",
                "PKI Actions",
                () => import("@/pages/pki-actions"),
              ),
              page(
                "playground",
                "Playground",
                () => import("@/pages/playground"),
              ),
              page("profile", "Profile", () => import("@/pages/profile")),
              {
                path: "*",
                handle: { title: "Not found" },
                element: <NotFound what="page" />,
              },
            ],
          },
        ],
      },
    ],
  },
];

/** Fetch the code of every page, so that opening one waits for its data only. */
export function fetchPages(of: RouteObject[]) {
  for (const route of of) {
    // One that fails is told when its page is opened.
    if (typeof route.lazy === "function") route.lazy().catch(() => {});
    fetchPages(route.children ?? []);
  }
}

export const router = createBrowserRouter(routes, {
  basename: import.meta.env.BASE_URL,
});
