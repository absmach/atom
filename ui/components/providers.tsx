"use client";

import { Toaster } from "@atom/ui/sonner";
import { TooltipProvider } from "@atom/ui/tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ThemeProvider } from "next-themes";
import * as React from "react";
import { isDecided } from "@/lib/graphql/client";

export function Providers({ children }: { children: React.ReactNode }) {
  const [queryClient] = React.useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: {
            refetchOnWindowFocus: false,
            retry: (failures, error) => failures < 1 && !isDecided(error),
            staleTime: 20_000,
          },
        },
      }),
  );

  return (
    <ThemeProvider
      attribute="class"
      defaultTheme="system"
      enableSystem
      // Its script is for pages a server renders; in the browser React warns of it.
      scriptProps={{ type: "text/plain" }}
    >
      <TooltipProvider delayDuration={150}>
        <QueryClientProvider client={queryClient}>
          {children}
        </QueryClientProvider>
        <Toaster richColors />
      </TooltipProvider>
    </ThemeProvider>
  );
}
