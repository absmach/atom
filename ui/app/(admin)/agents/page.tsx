"use client";

import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { graphqlClient } from "@/lib/graphql/client";
import { GLOBAL_TENANT } from "@/lib/tenant/context";

type Definition = {
  id: string;
  purpose: string;
  preference: string;
  source_ids: string[];
  timezone: string;
  daily_at: string | null;
  version: number;
  paused: boolean;
  next_due: number | null;
  model: string;
};
type Citation = {
  source_id: string;
  revision: number;
  start: number;
  end: number;
};
type Run = {
  id: string;
  status: string;
  version: number;
  answer: string | null;
  error: string | null;
  attempts: number;
  created_at: number;
  input_tokens: number;
  output_tokens: number;
  cost_micros: number;
  citations: Citation[];
  preview: {
    recipient: string;
    subject: string;
    body: string;
    digest: string;
    expires_at: number;
  } | null;
};
type Source = {
  id: string;
  name: string | null;
  revision: number;
  file: { contentType: string; sizeBytes: number; public: boolean } | null;
};
const blank: Definition = {
  id: "",
  purpose: "List the deadlines in these notes and cite each source.",
  preference: "Show deadlines first",
  source_ids: [],
  timezone: "UTC",
  daily_at: null,
  paused: false,
  next_due: null,
  version: 0,
  model: "",
};
const when = (seconds: number) => new Date(seconds * 1000).toLocaleString();
const message = (e: unknown) =>
  e instanceof Error ? e.message : "Request failed.";

export default function Digest() {
  const { selection } = useTenant();
  return (
    <section className="space-y-6">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">
          Document digest
        </h1>
        <p className="mt-1 text-sm text-muted-foreground">
          Save a private, cited report. Review the exact email before sending it
          to yourself.
        </p>
      </div>
      {selection.id === GLOBAL_TENANT ? (
        <p>Select a tenant in the sidebar to get started.</p>
      ) : (
        <Workspace key={selection.id} tenant={selection.id} />
      )}
    </section>
  );
}

function Workspace({ tenant }: { tenant: string }) {
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const url = (path: string) =>
    `/api/agents/${path}${path.includes("?") ? "&" : "?"}tenant_id=${encodeURIComponent(tenant)}`;
  async function api<T>(
    path: string,
    method = "GET",
    body?: object,
    signal?: AbortSignal,
  ): Promise<T> {
    const file = body instanceof File;
    const res = await fetch(url(path), {
      method,
      signal,
      cache: "no-store",
      body: file ? body : JSON.stringify(body),
      headers: {
        "x-atom-digest": "1",
        "content-type": file
          ? body.name.toLowerCase().endsWith(".md")
            ? "text/markdown"
            : "text/plain"
          : "application/json",
      },
    });
    if (!res.ok)
      throw new Error(
        (await res.json().catch(() => null))?.error ??
          `Request failed (${res.status}).`,
      );
    return res.status === 204 ? (undefined as T) : res.json();
  }
  const definitions = useQuery({
    queryKey: ["digests", tenant],
    queryFn: ({ signal }) =>
      api<Definition[]>("definitions", "GET", undefined, signal),
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  const sources = useQuery({
    queryKey: ["digest-sources", tenant],
    queryFn: ({ signal }) =>
      graphqlClient<{ resources: { items: Source[] } }>({
        query:
          'query Documents($tenant: ID!){resources(kind:"file",tenantId:$tenant,limit:100){items{id name revision file{contentType sizeBytes public}}}}',
        variables: { tenant },
        signal,
      }),
    staleTime: 0,
    gcTime: 0,
  });
  const current = selected ?? definitions.data?.[0]?.id ?? "";
  const definition = definitions.data?.find((d) => d.id === current) ?? blank;
  const history = useQuery({
    queryKey: ["digest-history", tenant, current],
    queryFn: ({ signal }) =>
      api<Run[]>(`definitions/${current}/runs`, "GET", undefined, signal),
    enabled: !!current,
    refetchInterval: 4000,
    refetchOnWindowFocus: true,
    retry: false,
    gcTime: 0,
    staleTime: 0,
  });
  const files = sources.isError
    ? []
    : (sources.data?.resources.items ?? []).filter(
        ({ file }) =>
          file &&
          !file.public &&
          file.sizeBytes > 0 &&
          file.sizeBytes <= 65536 &&
          ["text/plain", "text/markdown"].includes(file.contentType),
      );
  const label = (id: string) => files.find((s) => s.id === id)?.name ?? id;
  async function act(fn: () => Promise<void>) {
    setBusy(true);
    try {
      await fn();
    } catch (err) {
      toast.error(message(err));
    } finally {
      setBusy(false);
    }
  }
  async function save(d: Definition, run: boolean) {
    const {
      id,
      version,
      purpose,
      preference,
      source_ids,
      daily_at,
      timezone,
      paused,
    } = d;
    const saved = await api<Definition>(
      id ? `definitions/${id}` : "definitions",
      id ? "PUT" : "POST",
      {
        purpose,
        preference,
        source_ids,
        daily_at,
        timezone,
        paused,
        expected_version: version || undefined,
      },
    );
    await definitions.refetch();
    setSelected(saved.id);
    if (run) await start(saved.id);
    toast.success(run ? "Digest queued" : "Digest saved");
  }
  async function start(id: string) {
    await api(`definitions/${id}/runs`, "POST", {});
    if (current === id) await history.refetch();
  }
  function decide(run: Run, action: string) {
    return act(async () => {
      await api(
        `runs/${run.id}/${action}`,
        "POST",
        action === "cancel" ? {} : { digest: run.preview?.digest },
      );
      await history.refetch();
    });
  }
  if (definitions.isPending) return <p>Loading digests…</p>;
  if (definitions.isError)
    return (
      <p role="alert">
        Unable to open digests. Check your tenant access and whether agents are
        enabled. {message(definitions.error)}
      </p>
    );
  return (
    <div className="grid gap-6 xl:grid-cols-[minmax(18rem,2fr)_minmax(22rem,3fr)]">
      <div className="min-w-0 space-y-4">
        <select
          aria-label="Saved digest"
          className="w-full rounded-lg border bg-background p-2 text-sm"
          value={current}
          onChange={(e) => setSelected(e.target.value)}
        >
          <option value="">New digest</option>
          {definitions.data.map((d) => (
            <option key={d.id} value={d.id}>
              {d.purpose.slice(0, 72)} · v{d.version}
            </option>
          ))}
        </select>
        <Editor
          key={`${definition.id}:${definition.version}`}
          initial={definition}
          files={files}
          busy={busy}
          act={act}
          save={save}
          start={start}
          upload={async (file) => {
            const created = await api<Source>(
              `files?name=${encodeURIComponent(file.name)}`,
              "POST",
              file,
            );
            await sources.refetch();
            return created.id;
          }}
          remove={async (id) => {
            await api(`files/${id}`, "DELETE");
            await sources.refetch();
            if (current) await history.refetch();
          }}
        />
        {sources.isError && <p role="alert">{message(sources.error)}</p>}
      </div>
      <div className="min-w-0 space-y-4">
        <h2 className="text-lg font-semibold">Private reports</h2>
        {history.isError ? (
          <p role="alert">Access changed or the report is unavailable.</p>
        ) : !current || !history.data?.length ? (
          <p className="rounded-xl border border-dashed p-6 text-sm text-muted-foreground">
            Run a digest to see progress, sources and email previews here.
          </p>
        ) : (
          history.data.map((run) => (
            <article
              key={run.id}
              className="space-y-4 rounded-xl border bg-card p-5 text-sm shadow-sm"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span>
                  {when(run.created_at)} · v{run.version}
                </span>
                <Badge variant="secondary">
                  {run.status.replaceAll("_", " ")}
                </Badge>
              </div>
              {run.error && <p role="alert">{run.error}</p>}
              {run.answer && (
                <p className="whitespace-pre-wrap break-words">{run.answer}</p>
              )}
              {run.citations.map((c) => (
                <a
                  className="block break-words underline underline-offset-4"
                  key={c.source_id + c.start}
                  href={url(`files/${c.source_id}`)}
                  download={label(c.source_id)}
                >
                  {label(c.source_id)} · revision {c.revision}, bytes [{c.start}
                  , {c.end})
                </a>
              ))}
              {run.preview && (
                <div className="space-y-2 rounded-lg bg-muted p-4">
                  <h3 className="font-semibold">Email preview</h3>
                  <p className="break-all">To {run.preview.recipient}</p>
                  <p>{run.preview.subject}</p>
                  <p className="whitespace-pre-wrap break-words">
                    {run.preview.body}
                  </p>
                  {run.status === "awaiting_approval" && (
                    <>
                      <p className="text-xs">
                        Approval expires {when(run.preview.expires_at)}
                      </p>
                      <div className="flex gap-2">
                        <Button
                          disabled={busy}
                          onClick={() => decide(run, "approve")}
                        >
                          Approve email
                        </Button>
                        <Button
                          variant="outline"
                          disabled={busy}
                          onClick={() => decide(run, "reject")}
                        >
                          Reject
                        </Button>
                      </div>
                    </>
                  )}
                </div>
              )}
              {["queued", "running", "awaiting_approval", "approved"].includes(
                run.status,
              ) && (
                <Button
                  variant="outline"
                  disabled={busy}
                  onClick={() => decide(run, "cancel")}
                >
                  Cancel run
                </Button>
              )}
              {run.status === "outcome_unknown" && (
                <p>
                  Ask an operator to check SMTP acceptance before sending
                  another email.
                </p>
              )}
              <p className="text-xs text-muted-foreground">
                {run.attempts} attempts · {run.input_tokens} input /{" "}
                {run.output_tokens} output tokens · estimated $
                {(run.cost_micros / 1000000).toFixed(6)} USD
              </p>
            </article>
          ))
        )}
      </div>
    </div>
  );
}

type EditorProps = {
  initial: Definition;
  files: Source[];
  busy: boolean;
  act: (fn: () => Promise<void>) => Promise<void>;
  save: (d: Definition, run: boolean) => Promise<void>;
  start: (id: string) => Promise<void>;
  upload: (file: File) => Promise<string>;
  remove: (id: string) => Promise<void>;
};
function Editor({
  initial,
  files,
  busy,
  act,
  save,
  start,
  upload,
  remove,
}: EditorProps) {
  const [draft, setDraft] = useState(initial);
  function change(patch: Partial<Definition>) {
    setDraft((old) => ({ ...old, ...patch }));
  }
  const dirty = initial !== draft;
  const selected = draft.source_ids;
  function toggle(id: string) {
    change({
      source_ids: selected.includes(id)
        ? selected.filter((i) => i !== id)
        : [...selected, id],
    });
  }
  const valid =
    !!draft.purpose.trim() &&
    !!draft.timezone &&
    selected.length > 0 &&
    selected.length <= 4;
  return (
    <fieldset
      disabled={busy}
      className="space-y-4 rounded-xl border bg-card p-5 text-sm shadow-sm"
    >
      <label htmlFor="digest-purpose" className="block space-y-2">
        <span className="font-medium">What should the report cover?</span>
        <Textarea
          id="digest-purpose"
          maxLength={512}
          value={draft.purpose}
          onChange={(e) => change({ purpose: e.target.value })}
        />
      </label>
      <label htmlFor="digest-preference" className="block space-y-2">
        <span className="font-medium">Preference for this digest</span>
        <Input
          id="digest-preference"
          value={draft.preference}
          maxLength={256}
          onChange={(e) => change({ preference: e.target.value })}
        />
      </label>
      <div className="space-y-2">
        <h3 className="font-medium">Documents · {selected.length}/4</h3>
        <p className="text-muted-foreground">
          Select private text or Markdown files up to 64 KiB. The configured
          model receives matching passages.
        </p>
        {files.map((file) => (
          <div
            className="flex items-center justify-between gap-2"
            key={file.id}
          >
            <label className="flex min-w-0 gap-2">
              <input
                type="checkbox"
                checked={selected.includes(file.id)}
                disabled={selected.length === 4 && !selected.includes(file.id)}
                onChange={() => toggle(file.id)}
              />
              <span className="truncate">{file.name ?? file.id}</span>
            </label>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => {
                if (
                  window.confirm(
                    "Delete this source file from Atom for everyone?",
                  )
                )
                  void act(async () => {
                    await remove(file.id);
                    if (selected.includes(file.id)) toggle(file.id);
                  });
              }}
            >
              Delete
            </Button>
          </div>
        ))}
        {selected
          .filter((id) => !files.some((f) => f.id === id))
          .map((id) => (
            <Button variant="outline" key={id} onClick={() => toggle(id)}>
              Remove unlisted file {id.slice(0, 8)}
            </Button>
          ))}
        <Input
          aria-label="Upload document"
          type="file"
          accept=".txt,.md,text/plain,text/markdown"
          disabled={selected.length >= 4}
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = "";
            if (!file) return;
            if (file.size > 65536 || !file.size) {
              toast.error("Choose a nonempty file up to 64 KiB.");
              return;
            }
            void act(async () => toggle(await upload(file)));
          }}
        />
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <label htmlFor="digest-time">
          Daily time (optional)
          <Input
            id="digest-time"
            type="time"
            value={draft.daily_at ?? ""}
            onChange={(e) => change({ daily_at: e.target.value || null })}
          />
        </label>
        <label htmlFor="digest-zone">
          Time zone
          <Input
            id="digest-zone"
            placeholder="Asia/Kolkata"
            value={draft.timezone}
            onChange={(e) => change({ timezone: e.target.value })}
          />
        </label>
      </div>
      {initial.id && (
        <p className="text-xs text-muted-foreground">
          {initial.model} ·{" "}
          {initial.paused
            ? "Paused"
            : initial.next_due
              ? `Next run ${when(initial.next_due)}`
              : "Manual runs only"}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button
          disabled={!valid || draft.paused}
          onClick={() =>
            act(() =>
              dirty || !initial.id ? save(draft, true) : start(initial.id),
            )
          }
        >
          {dirty || !initial.id ? "Save and run" : "Run now"}
        </Button>
        <Button
          variant="outline"
          disabled={!valid}
          onClick={() => act(() => save(draft, false))}
        >
          Save
        </Button>
        {initial.id && (
          <Button
            variant="outline"
            onClick={() =>
              act(() => save({ ...initial, paused: !initial.paused }, false))
            }
          >
            {initial.paused ? "Resume" : "Pause"}
          </Button>
        )}
      </div>
    </fieldset>
  );
}
