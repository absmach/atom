"use client";

import { Button } from "@atom/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import {
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { useRecords } from "./client";
import { FieldInput, PrincipalInput } from "./field-input";
import {
  type AppField,
  type AppModel,
  fieldLabel,
  type RecordAccess,
} from "./model";

/** The app's action that seeing and changing who reaches a record is. */
const MANAGE = "manage_access";

type Holder = { id: string; kind: string; name: string | null };

/** A grant as Atom keeps it: of a template or of a custom role, to a caller
 * or to a group of them. */
type GrantInfo = {
  id: string;
  grant: string | null;
  principal_id: string | null;
  principal_kind: string | null;
  principal_name: string | null;
  group_type?: string | null;
  group_id?: string | null;
  expires_at: number | null;
};

/** Who can reach a record, for whoever may manage that: all who may do each
 * action, and the grants made on it. */
export function Reach({
  model: { name: model, grants = [] },
  models,
  id,
  access,
}: {
  model: AppModel;
  models: AppModel[];
  id: string;
  access: RecordAccess;
}) {
  if (!access.actions.some((a) => a.action === MANAGE && a.allowed))
    return null;
  return (
    <section aria-label="Access" className="grid gap-4 border-t pt-4">
      <Holders
        model={model}
        id={id}
        actions={access.actions.map((a) => a.action)}
      />
      <Grants model={model} id={id} />
      {grants.length > 0 ? (
        <Give model={model} models={models} templates={grants} id={id} />
      ) : null}
    </section>
  );
}

const query = (values: Record<string, string | null>) =>
  new URLSearchParams(
    Object.entries(values).filter((v): v is [string, string] => v[1] !== null),
  );

function Holders({
  model,
  id,
  actions,
}: {
  model: string;
  id: string;
  actions: string[];
}) {
  const client = useRecords();
  const [action, setAction] = React.useState("read");
  const holders = useInfiniteQuery({
    queryKey: ["app-access", client.id, client.tenant, "of", id, action],
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) => {
      const of = query({
        tenant_id: client.tenant,
        model,
        id,
        action,
        after: pageParam,
      });
      return client.request<{ items: Holder[]; next: string | null }>(
        `holders?${of}`,
        { signal },
      );
    },
    getNextPageParam: (last) => last.next,
    retry: false,
  });
  const all = holders.data?.pages.flatMap((p) => p.items);
  return (
    <div className="grid gap-2">
      <div className="flex items-center gap-2">
        <h3 className="text-sm font-semibold">Who may</h3>
        <Select value={action} onValueChange={setAction}>
          <SelectTrigger size="sm" aria-label="Action">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {actions.map((a) => (
              <SelectItem key={a} value={a}>
                {fieldLabel(a).toLowerCase()}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {holders.error ? (
        <p role="alert" className="text-sm text-destructive">
          {holders.error.message}
        </p>
      ) : null}
      {all?.length === 0 ? (
        <p className="text-sm text-muted-foreground">Nobody in this tenant.</p>
      ) : null}
      <ul className="grid gap-1 text-sm">
        {all?.map((h) => (
          <li key={h.id}>
            {h.name ?? h.id}{" "}
            <span className="text-xs text-muted-foreground">
              {fieldLabel(h.kind).toLowerCase()}
            </span>
          </li>
        ))}
      </ul>
      {holders.hasNextPage ? (
        <Button
          size="sm"
          variant="outline"
          className="w-fit"
          disabled={holders.isFetching}
          onClick={() => holders.fetchNextPage()}
        >
          Show more
        </Button>
      ) : null}
    </div>
  );
}

function Grants({ model, id }: { model: string; id: string }) {
  const client = useRecords();
  const queries = useQueryClient();
  const { data, error } = useQuery({
    queryKey: ["app-access", client.id, client.tenant, "grants", id],
    queryFn: ({ signal }) => {
      const of = query({
        tenant_id: client.tenant,
        resource_type: model,
        resource_id: id,
      });
      return client.request<{ items: GrantInfo[] }>(`grants?${of}`, { signal });
    },
    retry: false,
  });
  const revoke = useMutation({
    mutationFn: (grant: string) =>
      client.request(`grants/${grant}?${query({ tenant_id: client.tenant })}`, {
        method: "DELETE",
      }),
    onSuccess: () => {
      toast.success("The grant is taken back");
      queries.invalidateQueries({ queryKey: ["app-access"] });
    },
    onError: (e) => toast.error(e.message),
  });
  // An app without grants gives access by its roles and rules alone.
  if (error || !data) return null;
  return (
    <div className="grid gap-2">
      <h3 className="text-sm font-semibold">Grants on it</h3>
      {data.items.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          None. Whoever reaches it does so by a role or a rule.
        </p>
      ) : null}
      <ul className="grid gap-2 text-sm">
        {data.items.map((g) => {
          const kind = g.principal_kind ?? g.group_type;
          const to = g.principal_name ?? g.principal_id ?? g.group_id;
          return (
            <li key={g.id} className="flex items-center gap-2">
              <span className="min-w-0 grow">
                {fieldLabel(g.grant ?? "Custom role")} to {to}
                <span className="block text-xs text-muted-foreground">
                  {kind ? fieldLabel(kind).toLowerCase() : ""}
                  {g.expires_at
                    ? ` until ${new Date(g.expires_at * 1000).toLocaleString()}`
                    : ""}
                </span>
              </span>
              <Button
                size="sm"
                variant="outline"
                disabled={revoke.isPending}
                onClick={() => revoke.mutate(g.id)}
              >
                Take back
              </Button>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

const field = (name: string, type: string, optional: boolean): AppField => ({
  name,
  type,
  optional,
  tenant: false,
  required: !optional,
  kept: false,
});
const TO = field("to", "principal", false);
const UNTIL = field("until", "timestamp", true);

/** Gives someone one of the app's grants on the record, for good or a while. */
function Give({
  model,
  models,
  templates,
  id,
}: {
  model: string;
  models: AppModel[];
  templates: string[];
  id: string;
}) {
  const client = useRecords();
  const queries = useQueryClient();
  const [template, setTemplate] = React.useState(templates[0]);
  const [to, setTo] = React.useState("");
  const [until, setUntil] = React.useState("");
  const inputs = React.useId();
  const give = useMutation({
    mutationFn: () => {
      const [type, who] = to.split(":");
      return client.request("grants", {
        body: {
          tenant_id: client.tenant,
          template,
          principal: { type, id: who },
          resource: { type: model, id },
          expires_at: until ? Number(until) : undefined,
        },
      });
    },
    onSuccess: () => {
      toast.success("Access is given");
      setTo("");
      setUntil("");
      queries.invalidateQueries({ queryKey: ["app-access"] });
    },
    onError: (e) => toast.error(e.message),
  });
  return (
    <form
      className="grid gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        give.mutate();
      }}
    >
      <h3 className="text-sm font-semibold">Give access</h3>
      <Select value={template} onValueChange={setTemplate}>
        <SelectTrigger className="w-full" aria-label="Grant">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {templates.map((t) => (
            <SelectItem key={t} value={t}>
              {fieldLabel(t)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <div className="grid gap-1">
        <label className="text-sm" htmlFor={`${inputs}-to`}>
          To
        </label>
        <PrincipalInput
          id={`${inputs}-to`}
          field={TO}
          models={models}
          value={to}
          onChange={setTo}
        />
      </div>
      <fieldset className="grid gap-1">
        <legend className="text-sm">Until (left empty, it does not end)</legend>
        <FieldInput
          id={`${inputs}-until`}
          field={UNTIL}
          models={models}
          value={until}
          onChange={setUntil}
        />
      </fieldset>
      <Button
        type="submit"
        size="sm"
        className="w-fit"
        disabled={!to || give.isPending}
      >
        Give access
      </Button>
    </form>
  );
}
