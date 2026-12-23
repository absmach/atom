"use client";

import { AsyncCombobox, type ComboOption } from "@atom/ui/async-combobox";
import { Button } from "@atom/ui/button";
import { DateTimePicker } from "@atom/ui/date-time-picker";
import { Input } from "@atom/ui/input";
import { JsonEditor } from "@atom/ui/json-editor";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { Textarea } from "@atom/ui/textarea";
import { X } from "lucide-react";
import * as React from "react";
import { listQuery, readRecord, useRecords } from "./client";
import {
  type AppField,
  type AppModel,
  type AppRecord,
  type AppRecords,
  type Cursor,
  cursorAfter,
  defaultSort,
  fieldLabel,
  isNumber,
} from "./model";

const NONE = "__none__";
const PAGE = 20;
/** As many as a list gives at once: without text to search in the app, the
 * records read are looked through here. */
const MANY = 100;
const ID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;

type Props = {
  id: string;
  field: AppField;
  models: AppModel[];
  value: string;
  onChange: (value: string) => void;
};

/** What a person gives a field its value with. */
export function FieldInput({ id, field, models, value, onChange }: Props) {
  const none = field.optional ? "None" : null;
  switch (field.type) {
    case "ref": {
      const target = models.find((m) => m.name === field.target);
      if (!target) break;
      return (
        <RecordInput
          id={id}
          model={target}
          value={value}
          onChange={onChange}
          optional={field.optional}
        />
      );
    }
    case "principal":
      return (
        <PrincipalInput
          id={id}
          field={field}
          models={models}
          value={value}
          onChange={onChange}
        />
      );
    case "enum":
    case "bool": {
      const values =
        field.type === "bool"
          ? [
              ["true", "Yes"],
              ["false", "No"],
            ]
          : (field.values ?? []).map((v) => [v, v]);
      return (
        <Select
          value={value || (none ? NONE : "")}
          onValueChange={(v) => onChange(v === NONE ? "" : v)}
        >
          <SelectTrigger id={id} className="w-full">
            <SelectValue placeholder="Choose" />
          </SelectTrigger>
          <SelectContent>
            {none ? <SelectItem value={NONE}>{none}</SelectItem> : null}
            {values.map(([v, label]) => (
              <SelectItem key={v} value={v}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      );
    }
    case "timestamp":
      return (
        <DateTimePicker
          value={value && new Date(Number(value) * 1000).toISOString()}
          onChange={(at) =>
            onChange(at && String(Math.floor(Date.parse(at) / 1000)))
          }
        />
      );
    case "json":
      return <JsonEditor value={value} onChange={onChange} />;
    case "text":
      return (
        <Textarea
          id={id}
          rows={1}
          className="min-h-9"
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
      );
  }
  return (
    <Input
      id={id}
      type={isNumber(field) ? "number" : "text"}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

/** What a record is called where there is room for one line. */
export function nameOf(record: AppRecord): ComboOption {
  const name = record.name ?? record.title ?? record.label;
  return {
    value: record.id,
    label: name ? String(name) : `${record.id.slice(0, 8)}…`,
  };
}

/** Finds a record among those the caller may read. */
function RecordInput({
  id,
  model,
  value,
  onChange,
  optional,
}: {
  id: string;
  model: AppModel;
  value: string;
  onChange: (value: string) => void;
  optional: boolean;
}) {
  const client = useRecords();
  const searched = model.fields.some((f) => f.searched);
  const size = searched ? PAGE : MANY;
  const sort = defaultSort(model);
  // Pages follow the last record of the one before.
  const starts = React.useRef(new Map<string, Cursor>());

  const { caller } = client;
  const me = (search: string): ComboOption | null =>
    caller?.kind &&
    caller.kind === model.kind &&
    caller.name.toLowerCase().includes(search.toLowerCase())
      ? { value: caller.id, label: caller.name, detail: "you" }
      : null;
  const given = (search: string): ComboOption | null =>
    ID.test(search) ? { value: search, label: search } : null;

  async function fetchPage(at: {
    search: string;
    offset: number;
    signal?: AbortSignal;
  }) {
    const search = at.search.trim();
    const { queryFn } = listQuery(client, model.name, {
      sort,
      limit: size,
      search: searched && search ? search : undefined,
      after: starts.current.get(`${search}:${at.offset}`),
    });
    const page: AppRecords = await queryFn({
      signal: at.signal ?? new AbortController().signal,
    });
    const last = page.items.at(-1);
    const next = at.offset + size;
    const more = last && next < (page.total ?? 0);
    if (more) starts.current.set(`${search}:${next}`, cursorAfter(last, sort));
    const items = page.items
      .map(nameOf)
      .filter(
        (i) => searched || i.label.toLowerCase().includes(search.toLowerCase()),
      );
    // The rules may hide a record from someone who may still name it.
    for (const extra of [me(search), given(search)])
      if (
        at.offset === 0 &&
        extra &&
        !items.some((i) => i.value === extra.value)
      )
        items.unshift(extra);
    return { items, nextOffset: more ? next : null };
  }

  return (
    <div className="flex gap-1">
      <AsyncCombobox
        id={id}
        value={value}
        onChange={onChange}
        className="min-w-0 shrink"
        searchPlaceholder="Find by name or id"
        queryKey={["app-records", client.id, client.tenant, "of", model.name]}
        fetchPage={fetchPage}
        fetchSelected={async ({ value }) => {
          const record = await readRecord(client, model.name, value);
          if (record) return nameOf(record);
          return value === caller?.id ? me("") : null;
        }}
        placeholder={optional ? "None" : "Choose"}
        emptyText={`No ${fieldLabel(model.name).toLowerCase()} you may read.`}
      />
      {optional && value ? (
        <Button
          type="button"
          size="icon"
          variant="ghost"
          aria-label="Choose none"
          onClick={() => onChange("")}
        >
          <X />
        </Button>
      ) : null}
    </div>
  );
}

/** A caller of any kind: `human:<id>`. */
export function PrincipalInput({ id, field, models, value, onChange }: Props) {
  const kinds = models.filter((m) => m.kind);
  const [had, of] = value.split(":");
  const [picked, setPicked] = React.useState(had || kinds[0]?.kind || "");
  const kind = had || picked;
  const model = kinds.find((m) => m.kind === kind);
  return (
    <div className="grid grid-cols-[10rem_minmax(0,1fr)] gap-2">
      <Select
        value={kind}
        onValueChange={(k) => {
          setPicked(k);
          onChange("");
        }}
      >
        <SelectTrigger
          aria-label={`${fieldLabel(field.name)}: kind`}
          className="w-full"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {kinds.map((m) => (
            <SelectItem key={m.name} value={m.kind ?? ""}>
              {fieldLabel(m.name)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      {model ? (
        <RecordInput
          key={model.name}
          id={id}
          model={model}
          value={of ?? ""}
          onChange={(v) => onChange(v && `${kind}:${v}`)}
          optional={field.optional}
        />
      ) : null}
    </div>
  );
}
