import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { RouterProvider } from "react-router/dom";
import { Providers } from "@/components/providers";
import { fetchPages, router, routes } from "@/routes";
import "./globals.css";

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no root");

createRoot(root).render(
  <StrictMode>
    <Providers>
      <RouterProvider router={router} />
    </Providers>
  </StrictMode>,
);

// Once the page that was asked for is there.
addEventListener("load", () => setTimeout(fetchPages, 1000, routes));
