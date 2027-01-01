import { atomFetch } from "@/lib/auth/session";

/** One of the app's jobs: an operation that Atom runs later. */
export type Job = {
  job: string;
  /** None when the app does not declare the job any more. */
  operation: string | null;
  tenant_id: string | null;
  /** The record it is on; none for the clock of a job that comes again. */
  id: string | null;
  state: "waiting" | "running" | "failed";
  due_at: string;
  attempts: number;
  error: string | null;
};

async function asked(path: string, init?: RequestInit) {
  const response = await atomFetch(path, init);
  if (response.ok) return response;
  const { error } = await response.json().catch(() => ({}));
  throw new Error(error ?? `Atom answered ${response.status}`);
}

export async function listJobs(
  of: { failed?: boolean; limit: number; offset?: number },
  signal?: AbortSignal,
) {
  const query = new URLSearchParams(
    Object.entries(of)
      .filter(([, value]) => value !== undefined)
      .map(([key, value]) => [key, String(value)]),
  );
  const response = await asked(`/app/jobs?${query}`, { signal });
  return (await response.json()).items as Job[];
}

export async function retryJob({ job, id }: Pick<Job, "job" | "id">) {
  await asked("/app/jobs/retry", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ job, id }),
  });
}
