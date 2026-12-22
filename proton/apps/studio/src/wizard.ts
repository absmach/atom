import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ask } from "./server";

/** How far a new app is: see `studio/wizard.rs`. */
export type Stage = "about" | "questions" | "plan" | "building" | "done";
export type Asked = {
  question: string;
  options: string[];
  picked: string[];
  said: string;
};
type Plan = { text: string[]; parts: boolean[] };
export type NewAppState = {
  wizard: {
    stage: Stage;
    about: string;
    files: string[];
    notes: string[];
    questions: Asked[];
  };
  plan: Plan;
  sections: { label: string; hint: string }[];
  parts: [string, string][];
  /** Why the questions are not the agent's. */
  why?: string | null;
};

/** A part of what an agent makes, and how it stands: `studio/ready.rs`. */
export type Part = {
  name: string;
  /** Stale: it held, and what it is made of changed since. */
  stands: "missing" | "invalid" | "stale" | "valid";
  /** What is wrong with it. */
  why: string[];
};

/** The parts of an app that is being built. */
export function useParts(building: boolean) {
  return useQuery({
    queryKey: ["new-app", "parts"],
    queryFn: ({ signal }) => ask<Part[]>("/new-app/parts", { signal }),
    enabled: building,
  });
}

export function useNewApp() {
  return useQuery({
    queryKey: ["new-app"],
    queryFn: ({ signal }) => ask<NewAppState>("/new-app", { signal }),
  });
}

/** Keeps what was said, and shows what came of it. */
export function useKeep() {
  const client = useQueryClient();
  return async (path: string, init: Parameters<typeof ask>[1]) => {
    const state = await ask<NewAppState>(path, init);
    client.setQueryData(["new-app"], state);
    return state;
  };
}
