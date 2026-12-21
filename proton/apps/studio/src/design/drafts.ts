import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";

/** What was typed into a file and not saved, and the file it began from. */
export type Draft = { base: string; text: string };
type Drafts = Record<string, Draft>;

const KEY = ["drafts"];

/** Unsaved text by file. It outlives the page it was typed on. */
export function useDrafts() {
  const client = useQueryClient();
  const { data } = useQuery<Drafts>({
    queryKey: KEY,
    queryFn: () => ({}),
    initialData: {},
    gcTime: Number.POSITIVE_INFINITY,
  });
  const set = React.useCallback(
    (name: string, draft: Draft | null) =>
      client.setQueryData<Drafts>(KEY, (all) => {
        const { [name]: _, ...rest } = all ?? {};
        return draft ? { ...rest, [name]: draft } : rest;
      }),
    [client],
  );
  return [data, set] as const;
}

/** Ask before the window goes with text that was not saved. */
export function useKeepDrafts() {
  const [drafts] = useDrafts();
  const some = Object.keys(drafts).length > 0;
  React.useEffect(() => {
    if (!some) return;
    const ask = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener("beforeunload", ask);
    return () => removeEventListener("beforeunload", ask);
  }, [some]);
}
