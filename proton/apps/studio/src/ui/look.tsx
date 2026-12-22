import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import { Textarea } from "@atom/ui/textarea";
import * as React from "react";
import { ask } from "../server";
import { useWork } from "../work";
import type { Ui } from "./ui";

type Settings = Omit<Ui["settings"], "dev">;

/** How the UI should look, and what it is built with. */
export function Look({ ui }: { ui: Ui }) {
  const { offers } = ui;
  // Chosen here and on its way to the file.
  const [mine, setMine] = React.useState<Partial<Settings>>({});
  const [file, setFile] = React.useState(ui.settings);
  if (file !== ui.settings) {
    setFile(ui.settings);
    setMine({});
  }
  const s = { ...ui.settings, ...mine };
  const write = useWork((change: Partial<Settings>) =>
    ask("/ui", { method: "PUT", body: change }),
  );
  const save = (change: Partial<Settings>) => {
    setMine({ ...mine, ...change });
    write.mutate(change, { onError: () => setMine({}) });
  };
  if (ui.settings_error)
    return <p className="p-6 text-sm text-destructive">{ui.settings_error}</p>;
  return (
    <div className="mx-auto grid max-w-3xl gap-7 p-6">
      <Part title="Style">
        <Cards
          name="style"
          of={offers.styles}
          value={s.style}
          onChange={(style) => save({ style })}
        />
      </Part>
      <Part title="Accent colour">
        <div className="flex flex-wrap items-center gap-2">
          {offers.palettes.map((p) => p.colors.primary).map((color) => (
            <button
              key={color}
              type="button"
              aria-label={color}
              aria-pressed={s.color === color}
              style={{ backgroundColor: color }}
              className="size-8 rounded-full ring-offset-2 ring-offset-background aria-pressed:ring-2 aria-pressed:ring-foreground"
              onClick={() => save({ color })}
            />
          ))}
          <Text
            label="Another colour"
            placeholder="#2563eb"
            className="w-32"
            value={s.color}
            onSave={(color) => save({ color })}
          />
        </div>
      </Part>
      <Part title="Designed first for">
        <Cards
          name="device"
          className="sm:grid-cols-2"
          of={offers.devices.map((d) => [d, "It has to work on both"])}
          value={s.device || offers.devices[0]}
          onChange={(device) => save({ device })}
        />
      </Part>
      <Part title="Built with">
        <Cards
          name="technology"
          of={offers.technologies}
          value={s.technology || offers.technologies[0][0]}
          onChange={(technology) => save({ technology })}
        />
        <Text
          label="Something else to build it with"
          placeholder="Something else: a framework, a language…"
          value={
            offers.technologies.some(([t]) => t === s.technology)
              ? ""
              : s.technology
          }
          onSave={(technology) => {
            if (technology) save({ technology });
          }}
        />
      </Part>
      <Part title="Notes for the agent">
        <Notes value={s.notes} onSave={(notes) => save({ notes })} />
      </Part>
    </div>
  );
}

function Part({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid gap-2.5">
      <h2 className="font-semibold">{title}</h2>
      {children}
    </section>
  );
}

function Cards({
  name,
  of,
  value,
  className,
  onChange,
}: {
  name: string;
  of: [string, string][];
  value: string;
  className?: string;
  onChange: (value: string) => void;
}) {
  return (
    <div className={cn("grid gap-2", className)}>
      {of.map(([v, about]) => (
        <label
          key={v}
          htmlFor={`${name}-${v}`}
          className="flex cursor-pointer items-start gap-3 rounded-lg border bg-card p-3 text-sm hover:bg-muted has-checked:border-link has-checked:bg-tint"
        >
          <input
            id={`${name}-${v}`}
            type="radio"
            name={name}
            className="mt-1"
            checked={v === value}
            onChange={() => onChange(v)}
          />
          <span>
            <span className="block font-medium first-letter:uppercase">
              {v}
            </span>
            <span className="text-muted-foreground">{about}</span>
          </span>
        </label>
      ))}
    </div>
  );
}

/** Typed text, saved when it is left. What another program writes meanwhile
 * is shown, unless someone is typing. */
function useTyped(value: string, onSave: (value: string) => void) {
  const [typed, setTyped] = React.useState<string | null>(null);
  return {
    value: typed ?? value,
    onChange: (e: { target: { value: string } }) => setTyped(e.target.value),
    onBlur: () => {
      if (typed !== null && typed.trim() !== value) onSave(typed.trim());
      setTyped(null);
    },
  };
}

function Text({
  label,
  placeholder,
  className,
  value,
  onSave,
}: {
  label: string;
  placeholder: string;
  className?: string;
  value: string;
  onSave: (value: string) => void;
}) {
  return (
    <Input
      aria-label={label}
      placeholder={placeholder}
      className={className}
      {...useTyped(value, onSave)}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
      }}
    />
  );
}

function Notes({
  value,
  onSave,
}: {
  value: string;
  onSave: (value: string) => void;
}) {
  return (
    <Textarea
      aria-label="Notes for the agent"
      placeholder="Anything else: a site to look like, words to use, a logo…"
      className="min-h-28"
      {...useTyped(value, onSave)}
    />
  );
}
