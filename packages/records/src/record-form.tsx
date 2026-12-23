"use client";

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@atom/ui/alert-dialog";
import { Button } from "@atom/ui/button";
import { Label } from "@atom/ui/label";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { Moved, readRecord, useRecords, writeRecord } from "./client";
import { FieldInput } from "./field-input";
import {
  type AppField,
  type AppModel,
  type AppRecord,
  changed,
  type Draft,
  draftOf,
  fieldLabel,
  namedReferences,
  type RecordAccess,
  revisionOf,
  type Written,
  writable,
  writtenOf,
} from "./model";

const drafts = (fields: AppField[], record: AppRecord): Draft =>
  Object.fromEntries(fields.map((f) => [f.name, draftOf(f, record)]));

function useStale() {
  const queries = useQueryClient();
  return () => {
    queries.invalidateQueries({ queryKey: ["app-records"] });
    queries.invalidateQueries({ queryKey: ["app-access"] });
  };
}

/** Makes a record. Whether the rules allow it is known once it is sent, as
 * they are about its values. */
export function NewRecord({
  model,
  models,
  onDone,
}: {
  model: AppModel;
  models: AppModel[];
  /** The new record, or null when the caller may not read it. */
  onDone: (record: AppRecord | null) => void;
}) {
  const client = useRecords();
  const stale = useStale();
  const fields = writable(model);
  const [draft, setDraft] = React.useState<Draft>({});
  const create = useMutation({
    mutationFn: async () => {
      const values: Record<string, Written> = {};
      for (const f of fields) {
        // Left alone, it takes its default.
        if (f.required || draft[f.name])
          values[f.name] = writtenOf(f, draft[f.name] ?? "");
      }
      const made = await writeRecord(client, "create", {
        model: model.name,
        values,
      });
      // It is made, whatever becomes of reading it.
      return made
        ? readRecord(
            client,
            model.name,
            made.id,
            namedReferences(model, models),
          ).catch(() => null)
        : null;
    },
    onSuccess: (record) => {
      toast.success(`${fieldLabel(model.name)} created`);
      stale();
      onDone(record);
    },
  });
  return (
    <Fields
      fields={fields}
      models={models}
      draft={draft}
      onDraft={setDraft}
      onSubmit={() => create.mutate()}
      needed
    >
      <Wrong error={create.error} />
      <Button type="submit" disabled={create.isPending} className="w-fit">
        Create
      </Button>
    </Fields>
  );
}

/** Changes a record: the fields the caller may change, and of those only the
 * ones they did. */
export function EditRecord({
  model,
  models,
  record,
  access,
  onDone,
}: {
  model: AppModel;
  models: AppModel[];
  record: AppRecord;
  access: RecordAccess;
  onDone: () => void;
}) {
  const client = useRecords();
  const stale = useStale();
  const may = (name: string) => access.fields.find((f) => f.name === name);
  const fields = writable(model).filter(
    (f) => may(f.name)?.update && !(f.once && draftOf(f, record)),
  );
  // What the form was filled from; another's change moves it forward.
  const [before, setBefore] = React.useState(() => drafts(fields, record));
  const [draft, setDraft] = React.useState(before);
  const [theirs, setTheirs] = React.useState<AppField[]>([]);
  const mine = changed(fields, before, draft);

  const save = useMutation({
    mutationFn: async () => {
      const values: Record<string, Written> = {};
      for (const f of mine) values[f.name] = writtenOf(f, draft[f.name]);
      for (let tries = 1; ; tries++) {
        const fresh = await readRecord(client, model.name, record.id);
        if (!fresh) throw new Error("The record is gone, or no longer yours");
        const now = drafts(fields, fresh);
        const others = changed(fields, before, now);
        if (others.length > 0) {
          // Theirs fills what this person left alone, and theirs to weigh
          // where both changed it.
          const kept = mine.map((f) => [f.name, draft[f.name]]);
          setBefore(now);
          setDraft({ ...now, ...Object.fromEntries(kept) });
          setTheirs(others);
          return false;
        }
        try {
          await writeRecord(client, "update", {
            model: model.name,
            id: record.id,
            expected_revision: revisionOf(model, fresh),
            values,
          });
          return true;
        } catch (e) {
          // Written between the two: see what they did to it.
          if (!(e instanceof Moved) || tries === 3) throw e;
        }
      }
    },
    onSuccess: (saved) => {
      stale();
      if (!saved) return;
      toast.success("Saved");
      onDone();
    },
  });

  return (
    <Fields
      fields={fields}
      models={models}
      draft={draft}
      onDraft={setDraft}
      onSubmit={() => save.mutate()}
      unseen={(f) => !may(f.name)?.read}
    >
      {theirs.length > 0 ? (
        <Alert>
          <AlertTitle>Someone changed this record meanwhile</AlertTitle>
          <AlertDescription>
            <ul>
              {theirs.map((f) => (
                <li key={f.name}>
                  {fieldLabel(f.name)}
                  {mine.includes(f)
                    ? `: they wrote “${before[f.name] || "nothing"}”, and saving puts yours in its place`
                    : ": shown as it is now"}
                </li>
              ))}
            </ul>
          </AlertDescription>
        </Alert>
      ) : null}
      <Wrong error={save.error} />
      <Button
        type="submit"
        className="w-fit"
        disabled={save.isPending || mine.length === 0}
      >
        {theirs.length > 0 ? "Save anyway" : "Save"}
      </Button>
    </Fields>
  );
}

export function DeleteRecord({
  model,
  record,
  onDone,
}: {
  model: AppModel;
  record: AppRecord;
  onDone: () => void;
}) {
  const client = useRecords();
  const stale = useStale();
  const remove = useMutation({
    mutationFn: () =>
      writeRecord(client, "delete", {
        model: model.name,
        id: record.id,
        expected_revision: revisionOf(model, record),
      }),
    onSuccess: () => {
      toast.success(`${fieldLabel(model.name)} deleted`);
      stale();
      onDone();
    },
    onError: (e) => {
      toast.error(e.message);
      if (e instanceof Moved) stale();
    },
  });
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button size="sm" variant="outline" disabled={remove.isPending}>
          Delete
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Delete this record?</AlertDialogTitle>
          <AlertDialogDescription>
            {String(record.name ?? record.id)} is deleted, and it cannot be
            undone here.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            onClick={() => remove.mutate()}
          >
            Delete
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

function Fields({
  fields,
  models,
  draft,
  onDraft,
  onSubmit,
  needed = false,
  unseen,
  children,
}: {
  fields: AppField[];
  models: AppModel[];
  draft: Draft;
  onDraft: React.Dispatch<React.SetStateAction<Draft>>;
  onSubmit: () => void;
  /** Say which a new record needs. */
  needed?: boolean;
  unseen?: (field: AppField) => boolean;
  children: React.ReactNode;
}) {
  const id = React.useId();
  return (
    <form
      className="grid gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        onSubmit();
      }}
    >
      {fields.map((f) => (
        <div key={f.name} className="grid grid-cols-1 gap-1.5">
          <Label htmlFor={`${id}-${f.name}`}>
            {fieldLabel(f.name)}
            {needed && f.required ? (
              <span className="font-normal text-muted-foreground">needed</span>
            ) : null}
          </Label>
          <FieldInput
            id={`${id}-${f.name}`}
            field={f}
            models={models}
            value={draft[f.name] ?? ""}
            onChange={(value) => onDraft((d) => ({ ...d, [f.name]: value }))}
          />
          {unseen?.(f) ? (
            <p className="text-xs text-muted-foreground">
              You may change it, not read it: what it holds is not shown.
            </p>
          ) : null}
        </div>
      ))}
      {children}
    </form>
  );
}

function Wrong({ error }: { error: Error | null }) {
  return error ? (
    <p role="alert" className="text-sm text-destructive">
      {error.message}
    </p>
  ) : null;
}
