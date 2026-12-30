import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";
import { useState } from "react";
import { Failure } from "./access-rules";
import { ask } from "./server";
import { StatusIcon } from "./status";

type Change = {
  path: string;
  how: "new" | "changed" | "gone" | "conflict";
};
type Remote = { name: string; cloud: string; workspace: string; app: string };
type Code = {
  cloud: string | null;
  name: string;
  repository: boolean;
  within: string | null;
  branch: string | null;
  remote: Remote | null;
  changes: Change[];
  changed: number;
  last: { id: string; message: string } | null;
  ahead: number;
  behind: number;
};
type State = {
  code: Code;
  address: string;
  signing: string | null;
  failed: string | null;
};
type Workspace = {
  name: string;
  may_add: boolean;
  apps: { name: string; slug: string; may_push: boolean }[];
};

/** A call that changes something, after which all here is asked again. */
function useDo<T = void>(call: (of: T) => Promise<unknown>) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: call,
    onSettled: () => client.invalidateQueries({ queryKey: ["cloud"] }),
  });
}

const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** The project's code: committed, and kept in Atom Cloud. */
export function SaveCode() {
  const { data, error } = useQuery({
    queryKey: ["cloud", "state"],
    queryFn: ({ signal }) => ask<State>("/cloud", { signal }),
    // Git is used beside Studio too, which nothing tells of.
    refetchInterval: 5000,
  });
  return (
    <section className="grid gap-3">
      <div>
        <h2 className="font-semibold">Code</h2>
        <p className="text-sm text-muted-foreground">
          Commit what you made, and push it to Atom Cloud, where your team finds
          it. Your agent does the same when a piece of work is whole.
        </p>
      </div>
      {error ? <Failure error={error} /> : null}
      {data ? (
        <div className="grid gap-4 rounded-lg border bg-card p-4 text-sm">
          <Account state={data} />
          {data.code.within ? (
            <p>
              This project is a folder of the Git repository{" "}
              <code>{data.code.within}</code>. Commit it there. Atom Cloud takes
              only a project that is a repository of its own.
            </p>
          ) : (
            <>
              {data.code.cloud ? <Place code={data.code} /> : null}
              {data.code.repository ? <Changes code={data.code} /> : null}
            </>
          )}
        </div>
      ) : null}
    </section>
  );
}

function Account({
  state: { code, address, signing, failed },
}: {
  state: State;
}) {
  const [url, setUrl] = useState<string>();
  const begin = useDo(async () => {
    const { address: page } = await ask<{ address: string }>("/cloud/login", {
      body: { url: url ?? address },
    });
    // A browser may refuse it: the link below stays.
    window.open(page, "_blank", "noreferrer");
  });
  const end = useDo(() => ask("/cloud/login", { method: "DELETE" }));
  if (signing)
    return (
      <div className="flex flex-wrap items-center gap-2">
        <StatusIcon status="wait" />
        <span>Finish signing in in your browser.</span>
        <Button size="sm" variant="outline" asChild>
          <a href={signing} target="_blank" rel="noreferrer">
            Open the page <ExternalLink />
          </a>
        </Button>
        <Button size="sm" variant="ghost" onClick={() => end.mutate()}>
          Cancel
        </Button>
      </div>
    );
  if (code.cloud)
    return (
      <div className="flex flex-wrap items-center gap-2">
        <StatusIcon status="good" />
        <span>
          Signed in to {code.cloud.replace(/^https?:\/\//, "")}
          {code.name ? ` as ${code.name}` : ""}
        </span>
        <Button
          size="sm"
          variant="ghost"
          disabled={end.isPending}
          onClick={() => end.mutate()}
        >
          Sign out
        </Button>
        {end.error ? <Failure error={end.error} /> : null}
      </div>
    );
  return (
    <form
      className="grid gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        begin.mutate();
      }}
    >
      <div className="flex max-w-md gap-2">
        <Input
          aria-label="Address of Atom Cloud"
          value={url ?? address}
          onChange={(e) => setUrl(e.target.value)}
        />
        <Button type="submit" disabled={begin.isPending}>
          Sign in
        </Button>
      </div>
      {begin.error ? (
        <Failure error={begin.error} />
      ) : failed ? (
        <Failure error={new Error(failed)} />
      ) : null}
    </form>
  );
}

/** Which app's repository the code goes to. */
function Place({ code }: { code: Code }) {
  const [choosing, setChoosing] = useState(false);
  const r = code.remote;
  if (r && !choosing)
    return (
      <div className="flex flex-wrap items-center gap-2">
        <StatusIcon status={r.cloud === code.cloud ? "good" : "wait"} />
        <span>
          Kept in{" "}
          <a
            className="underline"
            href={`${r.cloud}/apps`}
            target="_blank"
            rel="noreferrer"
          >
            {r.workspace}/{r.app}
          </a>
          {r.cloud === code.cloud
            ? ""
            : ` at ${r.cloud}, where you are not signed in`}
        </span>
        <Button size="sm" variant="ghost" onClick={() => setChoosing(true)}>
          Change
        </Button>
      </div>
    );
  return <Choose code={code} done={() => setChoosing(false)} />;
}

/** An app's own part of its address. */
const slugged = (name: string) =>
  name
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^[^a-z]+|-+$/g, "")
    .slice(0, 40);

function Choose({ code, done }: { code: Code; done: () => void }) {
  const [name, setName] = useState("");
  const [typed, setTyped] = useState<string>();
  const slug = typed ?? slugged(name);
  const [workspace, setWorkspace] = useState<string>();
  const { data, error } = useQuery({
    queryKey: ["cloud", "apps", code.cloud],
    queryFn: ({ signal }) => ask<Workspace[]>("/cloud/apps", { signal }),
  });
  const connect = useDo(
    async (to: { workspace: string; app: string; name?: string }) => {
      await ask("/cloud/connect", { body: to });
      done();
    },
  );
  if (error) return <Failure error={error} />;
  if (!data)
    return <p className="text-muted-foreground">Asking for your apps…</p>;
  const open = data.filter((w) => w.may_add);
  const to = workspace ?? open[0]?.name;
  const apps = data.flatMap((w) =>
    w.apps.filter((a) => a.may_push).map((a) => ({ ...a, workspace: w.name })),
  );
  return (
    <div className="grid gap-3">
      <h3 className="font-medium">Which app is this?</h3>
      {apps.length ? (
        <ul className="grid gap-1">
          {apps.map((a) => (
            <li
              key={`${a.workspace}/${a.slug}`}
              className="flex items-center justify-between gap-2"
            >
              <span className="min-w-0 truncate">
                {a.name}{" "}
                <span className="text-muted-foreground">
                  {a.workspace}/{a.slug}
                </span>
              </span>
              <Button
                size="sm"
                variant="outline"
                aria-label={`Use ${a.workspace}/${a.slug}`}
                disabled={connect.isPending}
                onClick={() =>
                  connect.mutate({ workspace: a.workspace, app: a.slug })
                }
              >
                Use
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      {to ? (
        <form
          className="flex flex-wrap gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            connect.mutate({ workspace: to, app: slug, name: name.trim() });
          }}
        >
          <Input
            aria-label="Name of a new app"
            placeholder="A new app's name"
            className="w-56"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          {name.trim() ? (
            <Input
              aria-label="Its web address"
              className="w-56"
              maxLength={40}
              value={slug}
              onChange={(e) => setTyped(e.target.value)}
            />
          ) : null}
          {open.length > 1 ? (
            <select
              aria-label="Workspace"
              className="h-9 rounded-md border bg-background px-2"
              value={to}
              onChange={(e) => setWorkspace(e.target.value)}
            >
              {open.map((w) => (
                <option key={w.name}>{w.name}</option>
              ))}
            </select>
          ) : null}
          <Button
            type="submit"
            variant="outline"
            disabled={connect.isPending || !name.trim() || !slug}
          >
            Add to {to}
          </Button>
          {name.trim() ? (
            <p className="w-full text-muted-foreground">
              The second is its web address and its repository's name, which
              cannot be changed later.
            </p>
          ) : null}
        </form>
      ) : (
        <p className="text-muted-foreground">
          {data.length
            ? "You may not add an app to your workspaces."
            : "You are in no workspace yet."}{" "}
          <a
            className="underline"
            href={code.cloud ?? undefined}
            target="_blank"
            rel="noreferrer"
          >
            Start one in Atom Cloud
          </a>
        </p>
      )}
      {code.remote ? (
        <Button size="sm" variant="ghost" className="w-fit" onClick={done}>
          Keep {code.remote.workspace}/{code.remote.app}
        </Button>
      ) : null}
      {connect.error ? <Failure error={connect.error} /> : null}
    </div>
  );
}

const HOW: Record<Change["how"], string> = {
  new: "new",
  changed: "changed",
  gone: "deleted",
  conflict: "conflict",
};

function Changes({ code }: { code: Code }) {
  const [message, setMessage] = useState("");
  /** Files the person leaves out. */
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set());
  const push = useDo(() => ask("/cloud/push", { method: "POST" }));
  const commit = useDo(async (then: "push" | "stay") => {
    // Every change without names: also those the list has no room for.
    const some = code.changes.some((c) => left.has(c.path));
    const files = code.changes.filter((c) => !left.has(c.path));
    await ask("/cloud/commit", {
      body: { message, files: some ? files.map((c) => c.path) : [] },
    });
    setMessage("");
    setLeft(new Set());
    if (then === "push") await push.mutateAsync().catch(() => {});
  });
  const connected = !!code.remote && code.remote.cloud === code.cloud;
  const busy = commit.isPending || push.isPending;
  const none = code.changes.every((c) => left.has(c.path));
  return (
    <div className="grid gap-3">
      <p className="flex items-center gap-2">
        <StatusIcon status={code.changed || code.ahead ? "wait" : "good"} />
        <span>
          {code.branch ? (
            <code>{code.branch}</code>
          ) : (
            "No branch is checked out"
          )}
          {": "}
          {code.changed
            ? `${count(code.changed, "file")} changed since the last commit`
            : "everything is committed"}
          {code.remote && code.ahead
            ? `, ${count(code.ahead, "commit")} to push`
            : ""}
          {code.behind ? `, ${count(code.behind, "commit")} to pull` : ""}
        </span>
      </p>
      {code.changed ? (
        <form
          className="grid gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            commit.mutate(connected ? "push" : "stay");
          }}
        >
          <ul className="grid max-h-60 gap-1 overflow-auto">
            {code.changes.map((c) => (
              <li key={c.path}>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={!left.has(c.path)}
                    onChange={(e) => {
                      const now = new Set(left);
                      if (e.target.checked) now.delete(c.path);
                      else now.add(c.path);
                      setLeft(now);
                    }}
                  />
                  <code className="min-w-0 truncate">{c.path}</code>
                  <span className="text-muted-foreground">{HOW[c.how]}</span>
                </label>
              </li>
            ))}
            {code.changed > code.changes.length ? (
              <li className="text-muted-foreground">
                and {code.changed - code.changes.length} more
              </li>
            ) : null}
          </ul>
          <textarea
            aria-label="What changed"
            placeholder="What changed, as in: Let members cancel a booking"
            rows={2}
            className="rounded-md border bg-background px-3 py-2"
            value={message}
            onChange={(e) => setMessage(e.target.value)}
          />
          <div className="flex flex-wrap gap-2">
            {connected ? (
              <Button type="submit" disabled={busy || none || !message.trim()}>
                {busy ? "Working…" : "Commit and push"}
              </Button>
            ) : null}
            <Button
              type="button"
              variant={connected ? "outline" : "default"}
              disabled={busy || none || !message.trim()}
              onClick={() => commit.mutate("stay")}
            >
              Commit
            </Button>
          </div>
        </form>
      ) : null}
      {connected && code.ahead ? (
        <Button
          className="w-fit"
          variant={code.changed ? "outline" : "default"}
          disabled={busy}
          onClick={() => push.mutate()}
        >
          Push {count(code.ahead, "commit")}
        </Button>
      ) : null}
      {commit.error ? <Failure error={commit.error} /> : null}
      {push.error ? <Failure error={push.error} /> : null}
    </div>
  );
}
