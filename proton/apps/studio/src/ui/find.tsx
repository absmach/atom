import { Button } from "@atom/ui/button";
import {
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from "@atom/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@atom/ui/popover";
import { Search } from "lucide-react";
import * as React from "react";

/** How well a title fits what is typed: each word is in it somewhere, and
 * those that begin with it come first. */
export function fits(title: string, typed: string): number {
  const [t, q] = [title.toLowerCase(), typed.trim().toLowerCase()];
  if (!q.split(/\s+/).every((word) => t.includes(word))) return 0;
  return t.startsWith(q) ? 1 : 0.5;
}

/** Go to a screen of the board by its name. */
export function Find({
  screens,
  selected,
  onFind,
}: {
  screens: { key: string; title: string }[];
  selected: string | null;
  /** The screen is chosen, and takes the keyboard. */
  onFind: (key: string) => void;
}) {
  const [open, setOpen] = React.useState(false);
  const found = React.useRef<string | null>(null);
  const none = screens.length === 0;
  React.useEffect(() => {
    if (none) return;
    const down = (e: KeyboardEvent) => {
      const at = e.composedPath()[0];
      const typing =
        at instanceof HTMLElement &&
        !!at.closest("input, textarea, select, [contenteditable]");
      const find =
        (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey
          ? e.key.toLowerCase() === "f"
          : e.key === "/" && !typing;
      if (!find || e.defaultPrevented) return;
      e.preventDefault();
      setOpen(true);
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  }, [none]);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          size="sm"
          variant="ghost"
          disabled={none}
          title="Find a screen by its name (Ctrl+F or /)"
        >
          <Search /> Find
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        className="p-0"
        onCloseAutoFocus={(e) => {
          if (!found.current) return;
          // Not back to the button: on to the screen.
          e.preventDefault();
          onFind(found.current);
          found.current = null;
        }}
      >
        <Command
          label="Find a screen"
          filter={(_, typed, [title] = []) => fits(title ?? "", typed)}
        >
          <CommandInput placeholder="Find a screen" />
          <CommandList>
            <CommandEmpty>No screen has that name</CommandEmpty>
            {screens.map((s) => (
              <CommandItem
                key={s.key}
                value={s.key}
                keywords={[s.title]}
                data-checked={s.key === selected}
                onSelect={() => {
                  found.current = s.key;
                  setOpen(false);
                }}
              >
                {s.title}
              </CommandItem>
            ))}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
