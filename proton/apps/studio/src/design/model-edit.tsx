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
import { Checkbox } from "@atom/ui/checkbox";
import { Input } from "@atom/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { X } from "lucide-react";
import * as React from "react";
import { useEmbedded } from "../embedded";
import { ask } from "../server";
import { useWork } from "../work";
import { type Design, type Model, typeText } from "./model";

/** What the page showed of the model's declaration when a change began. */
type Seen = { seen?: Design["declared"][string] };

export type Change = Seen &
  (
    | {
        do: "save_field";
        model: string;
        old: string | null;
        name: string;
        type: string;
        optional: boolean;
      }
    | { do: "remove_field"; model: string; name: string }
    | { do: "add_model" | "remove_model"; name: string }
    | { do: "set_index"; model: string; fields: string[]; on: boolean }
  );

/** Changes the model in its source. */
export function useChange(said: string) {
  return useWork(
    (change: Change) => ask("/design", { body: change }),
    () => said,
  );
}

type FieldDraft = Seen & {
  old: string | null;
  name: string;
  type: string;
  optional: boolean;
};
const NEW: FieldDraft = {
  old: null,
  name: "",
  type: "String",
  optional: false,
};

/** A model's fields. Those the project declares can be changed. */
export function Fields({ design, model: m }: { design: Design; model: Model }) {
  const embedded = useEmbedded();
  const { fields: declared = {} } = design.declared[m.name] ?? {};
  const [draft, setDraft] = React.useState(NEW);
  const change = useChange("The model's source is changed");
  const editing = draft.old !== null;

  return (
    <div className="grid gap-2">
      <ul className="grid font-mono text-xs">
        {Object.values(m.fields).map((f) => {
          const type = declared[f.name];
          const editable = type && !embedded;
          return (
            <li key={f.name} className="flex min-h-7 items-center gap-2">
              {editable ? (
                <button
                  type="button"
                  title="Change this field"
                  aria-pressed={draft.old === f.name}
                  className="rounded px-1 py-0.5 hover:bg-muted aria-pressed:bg-tint aria-pressed:text-link"
                  onClick={() =>
                    setDraft({
                      old: f.name,
                      name: f.name,
                      type,
                      optional: f.optional,
                      // Saved only over the field as it is now.
                      seen: design.declared[m.name],
                    })
                  }
                >
                  {f.name}
                </button>
              ) : (
                <span className={type ? "px-1" : "px-1 opacity-60"}>
                  {f.name}
                </span>
              )}
              <span className="ml-auto min-w-0 truncate text-muted-foreground">
                {typeText(f.ty)}
                {f.optional ? "?" : ""}
                {f.unique ? " unique" : ""}
              </span>
              {editable ? (
                <Button
                  size="icon-xs"
                  variant="ghost"
                  aria-label={`Remove ${f.name}`}
                  disabled={change.isPending}
                  onClick={() =>
                    change.mutate({
                      do: "remove_field",
                      model: m.name,
                      name: f.name,
                      seen: design.declared[m.name],
                    })
                  }
                >
                  <X />
                </Button>
              ) : null}
            </li>
          );
        })}
      </ul>
      <form
        hidden={embedded}
        className="grid gap-2 rounded-md border p-2 [&[hidden]]:hidden"
        onSubmit={(e) => {
          e.preventDefault();
          change.mutate(
            {
              do: "save_field",
              model: m.name,
              ...draft,
              name: draft.name.trim(),
            },
            { onSuccess: () => setDraft(NEW) },
          );
        }}
      >
        <div className="flex gap-2">
          <Input
            aria-label={editing ? "Name" : "New field"}
            placeholder="New field"
            className="h-8"
            value={draft.name}
            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
          />
          <Select
            value={draft.type}
            onValueChange={(type) => setDraft({ ...draft, type })}
          >
            <SelectTrigger size="sm" aria-label="Type" className="w-36">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {design.types.map((t) => (
                <SelectItem key={t} value={t}>
                  {t}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="flex items-center gap-2">
          <label
            htmlFor="field-optional"
            className="mr-auto flex items-center gap-2"
          >
            <Checkbox
              id="field-optional"
              checked={draft.optional}
              onCheckedChange={(on) =>
                setDraft({ ...draft, optional: on === true })
              }
            />
            May be left empty
          </label>
          {editing ? (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => setDraft(NEW)}
            >
              Cancel
            </Button>
          ) : null}
          <Button
            type="submit"
            size="sm"
            disabled={!draft.name.trim() || change.isPending}
          >
            {editing ? "Save field" : "Add field"}
          </Button>
        </div>
      </form>
    </div>
  );
}

/** What a model is searched by, beside its id. */
export function Indexes({ model: m }: { model: Model }) {
  const embedded = useEmbedded();
  const [text, setText] = React.useState("");
  const change = useChange("The model's source is changed");
  const fields = text
    .split(",")
    .map((f) => f.trim())
    .filter(Boolean);
  const unknown = fields.find((f) => !m.fields[f]);
  return (
    <div className="grid gap-2">
      <ul className="font-mono text-xs">
        {m.indexes.map((of) => (
          <li key={of.join()} className="flex items-center justify-between">
            {of.join(", ")}
            <Button
              hidden={embedded}
              size="icon-xs"
              variant="ghost"
              aria-label={`Remove the index on ${of.join(", ")}`}
              disabled={change.isPending}
              onClick={() =>
                change.mutate({
                  do: "set_index",
                  model: m.name,
                  fields: of,
                  on: false,
                })
              }
            >
              <X />
            </Button>
          </li>
        ))}
      </ul>
      <form
        hidden={embedded}
        className="flex gap-2 [&[hidden]]:hidden"
        onSubmit={(e) => {
          e.preventDefault();
          change.mutate(
            { do: "set_index", model: m.name, fields, on: true },
            { onSuccess: () => setText("") },
          );
        }}
      >
        <Input
          aria-label="Fields of a new index"
          placeholder="Fields, such as shop, status"
          className="h-8"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <Button
          type="submit"
          size="sm"
          variant="outline"
          disabled={fields.length === 0 || !!unknown || change.isPending}
        >
          Add index
        </Button>
      </form>
      {unknown && text.endsWith(",") ? (
        <p className="text-destructive">
          {m.name} has no field {unknown}.
        </p>
      ) : null}
    </div>
  );
}

export function NewModel({ onMade }: { onMade: (name: string) => void }) {
  const [name, setName] = React.useState("");
  const change = useChange(`${name} is in the schema`);
  return (
    <form
      className="flex gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        change.mutate(
          { do: "add_model", name },
          {
            onSuccess: () => {
              setName("");
              onMade(name);
            },
          },
        );
      }}
    >
      <Input
        aria-label="New model"
        placeholder="Name, such as Invoice"
        className="h-8"
        value={name}
        onChange={(e) => setName(e.target.value.trim())}
      />
      <Button type="submit" size="sm" disabled={!name || change.isPending}>
        Add model
      </Button>
    </form>
  );
}

export function RemoveModel({
  name,
  onRemoved,
}: {
  name: string;
  onRemoved: () => void;
}) {
  const change = useChange(`${name} is no longer in the schema`);
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button size="sm" variant="outline" className="justify-self-start">
          Remove {name}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Remove {name} from the schema?</AlertDialogTitle>
          <AlertDialogDescription>
            Its declaration goes. Rules and models that name it stay, and are
            shown as problems until you change them. The database keeps its
            table until a migration drops it.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            onClick={() =>
              change.mutate(
                { do: "remove_model", name },
                { onSuccess: onRemoved },
              )
            }
          >
            Remove {name}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
