import { Toaster } from "@atom/ui/sonner";
import { TooltipProvider } from "@atom/ui/tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ThemeProvider } from "next-themes";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { AgentsProvider } from "./agent-context";
import { StudioNavigation } from "./navigation";
import { Gate } from "./no-token";
import { Shell } from "./shell";
import "./globals.css";

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no root");

// The server says when something changed, so nothing is asked again by itself.
const queries = new QueryClient({
  defaultOptions: {
    queries: {
      retry: false,
      staleTime: Number.POSITIVE_INFINITY,
      refetchOnWindowFocus: false,
      networkMode: "always",
    },
    mutations: { networkMode: "always" },
  },
});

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
            <StudioNavigation>
              <AgentsProvider>
                <Shell />
              </AgentsProvider>
            </StudioNavigation>
          </Gate>
        </QueryClientProvider>
        <Toaster richColors />
      </TooltipProvider>
    </ThemeProvider>
  </StrictMode>,
);
