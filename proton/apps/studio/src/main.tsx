import { PaneKeeperContext } from "@atom/ui/pane";
import { Toaster } from "@atom/ui/sonner";
import { TooltipProvider } from "@atom/ui/tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ThemeProvider } from "next-themes";
import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { AgentsProvider } from "./agent-context";
import { goBack, StudioNavigation } from "./navigation";
import { Gate } from "./no-token";
import { poppedTerminal } from "./popped";
import { token } from "./server";
import { opening, Shell } from "./shell";
import { PANES } from "./view";
import "./globals.css";

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no root");

// The server says when something changed, so nothing is asked again by itself.
const queries = new QueryClient({
  defaultOptions: {
    queries: {
      // The server's answer stands. A browser drops what is on its way when
      // Docker makes a network, as it does once the app starts.
      retry: (tries, e) => e instanceof TypeError && tries < 4,
      retryDelay: 300,
      staleTime: Number.POSITIVE_INFINITY,
      refetchOnWindowFocus: false,
      networkMode: "always",
    },
    mutations: { networkMode: "always" },
  },
});

// A terminal popped out of Studio's agents' pane is all its window shows;
// the terminal comes only with it.
const popped = poppedTerminal(location.pathname);
const TerminalWindow = lazy(() =>
  import("./terminal").then((m) => ({ default: m.TerminalWindow })),
);

const show = () =>
  createRoot(root).render(
    <StrictMode>
      <ThemeProvider
        attribute="class"
        defaultTheme="system"
        enableSystem
        scriptProps={{ type: "text/plain" }}
      >
        <TooltipProvider delayDuration={150}>
          <QueryClientProvider client={queries}>
            <Gate>
              {popped != null ? (
                <Suspense fallback={null}>
                  <TerminalWindow id={popped} />
                </Suspense>
              ) : (
                <StudioNavigation>
                  <AgentsProvider>
                    <PaneKeeperContext value={PANES}>
                      <Shell />
                    </PaneKeeperContext>
                  </AgentsProvider>
                </StudioNavigation>
              )}
            </Gate>
          </QueryClientProvider>
          <Toaster richColors />
        </TooltipProvider>
      </ThemeProvider>
    </StrictMode>,
  );
// Where it was left, and that tab loaded; should the tab fail to load, it
// says so where it would be. Without a token there is only the page that
// says how to get one.
if (token && popped == null) goBack().then(opening).then(show, show);
else show();
