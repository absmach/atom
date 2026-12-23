"use client";

import { Button } from "@atom/ui/button";
import {
  useInfiniteQuery,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { listQuery, Moved, type RecordsClient, useRecords } from "./client";
import { FieldInput, nameOf } from "./field-input";
import {
  type AppModel,
  type AppRecord,
  type AppSet,
  fieldLabel,
  type RecordAccess,
  revisionOf,
} from "./model";

const PAGE = 50;

/** The sets of a record that the caller may read or change. */
export function Sets(props: {
  model: AppModel;
  models: AppModel[];
  record: AppRecord;
  access: RecordAccess;
}) {
  return props.model.sets?.map((set) => {
    const may = props.access.fields.find((f) => f.name === set.name);
    if (!may?.read && !may?.update) return null;
    return <Members key={set.name} {...props} set={set} may={may} />;
  });
}

/** A page of who is in a set, by name where the caller may read them. */
export async function membersPage(
  client: RecordsClient,
  of: { model: string; id: string; set: AppSet; after: string | null },
  signal: AbortSignal,
) {
  const { model, id, set, after } = of;
  const asked = new URLSearchParams({
    model,
    id,
    field: set.name,
    limit: String(PAGE),
  });
  if (client.tenant) asked.set("tenant_id", client.tenant);
  if (after) asked.set("after", after);
  const { items, next } = await client.request<{
    items: { id: string }[];
    next: string | null;
  }>(`members?${asked}`, { signal });
  if (items.length === 0) return { members: [], next };
  const ids = items.map((i) => i.id);
  const named = await listQuery(client, set.target, {
    filters: [{ field: "id", op: "in", values: ids }],
    limit: PAGE,
    total: false,
  }).queryFn({ signal });
  const names = new Map(named.items.map((r) => [r.id, nameOf(r).label]));
  return {
    members: ids.map((id) => ({ id, name: names.get(id) ?? id })),
    next,
  };
}

function Members({
  model,
  models,
  record,
  set,
  may,
}: {
  model: AppModel;
  models: AppModel[];
  record: AppRecord;
  set: AppSet;
  may: { read: boolean; update: boolean };
}) {
  const client = useRecords();
  const queries = useQueryClient();
  const input = React.useId();
  const [picked, setPicked] = React.useState("");
  const label = fieldLabel(set.name);
  const of = { model: model.name, id: record.id, set };
  const page = useInfiniteQuery({
    // With the lists, so that a write makes it old too.
    queryKey: [
      "app-records",
      client.id,
      client.tenant,
      "set",
      model.name,
      record.id,
      set.name,
    ],
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      membersPage(client, { ...of, after: pageParam }, signal),
    getNextPageParam: (last) => last.next,
    enabled: may.read,
    retry: false,
  });
  const change = useMutation({
    mutationFn: ({ member, remove }: { member: string; remove: boolean }) =>
      client.request("members", {
        body: {
          tenant_id: client.tenant,
          model: model.name,
          id: record.id,
          expected_revision: revisionOf(model, record),
          field: set.name,
          member,
          remove,
        },
      }),
    onSuccess: (_, { remove }) => {
      toast.success(remove ? "Taken out" : "Added");
      if (!remove) setPicked("");
      // The next change is of the revision that this one made.
      return queries.invalidateQueries({ queryKey: ["app-records"] });
    },
    onError: (e) => {
      toast.error(e.message);
      if (e instanceof Moved)
        queries.invalidateQueries({ queryKey: ["app-records"] });
    },
  });
  const members = page.data?.pages.flatMap((p) => p.members);
  return (
    <section aria-label={label} className="grid gap-2 border-t pt-4">
      <h3 className="text-sm font-semibold">{label}</h3>
      {may.read ? null : (
        <p className="text-sm text-muted-foreground">
          You may change it, not read it: who is in it is not shown.
        </p>
      )}
      {page.error ? (
        <p role="alert" className="text-sm text-destructive">
          {page.error.message}
        </p>
      ) : null}
      {members?.length === 0 ? (
        <p className="text-sm text-muted-foreground">None yet.</p>
      ) : null}
      <ul className="grid gap-1 text-sm">
        {members?.map((m) => (
          <li key={m.id} className="flex items-center gap-2">
            <span className="min-w-0 grow truncate">{m.name}</span>
            {may.update ? (
              <Button
                size="sm"
                variant="outline"
                aria-label={`Take out ${m.name}`}
                disabled={change.isPending}
                onClick={() => change.mutate({ member: m.id, remove: true })}
              >
                Take out
              </Button>
            ) : null}
          </li>
        ))}
      </ul>
      {page.hasNextPage ? (
        <Button
          size="sm"
          variant="outline"
          className="w-fit"
          disabled={page.isFetching}
          onClick={() => page.fetchNextPage()}
        >
          Show more
        </Button>
      ) : null}
      {may.update ? (
        <form
          className="flex items-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            change.mutate({ member: picked, remove: false });
          }}
        >
          <div className="grid min-w-0 grow gap-1">
            <label className="text-sm" htmlFor={input}>
              Add to {label.toLowerCase()}
            </label>
            <FieldInput
              id={input}
              field={{
                name: set.name,
                type: "ref",
                target: set.target,
                optional: false,
                tenant: false,
                required: true,
                kept: false,
              }}
              models={models}
              value={picked}
              onChange={setPicked}
            />
          </div>
          <Button
            type="submit"
            size="sm"
            disabled={!picked || change.isPending}
          >
            Add
          </Button>
        </form>
      ) : null}
    </section>
  );
}
