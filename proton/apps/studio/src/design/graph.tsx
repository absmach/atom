import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import { Minus, Plus } from "lucide-react";
import * as React from "react";
import { finds } from "../ui/find";
import {
  type Design,
  found,
  type Layout,
  type Models,
  type Node,
} from "./model";
import {
  center,
  curve,
  fit,
  HEADER,
  ROW,
  type Size,
  type View,
  WIDTH,
  zoomAt,
} from "./view";

export type Show = { built_in: boolean; generated: boolean };

/** How wide a model's card is, with the space around it. */
const CARD = 400;

/** How long typing rests, in ms, before what it found is opened. */
const REST = 200;

const TONES = {
  root: "text-cyan-500",
  scoped: "text-link",
  global: "text-muted-foreground",
  built_in: "text-fuchsia-500",
  generated: "text-emerald-500",
};

const tone = (n: Node) => (n.made === "project" ? n.tone : n.made);
const clip = (s: string, n: number) =>
  s.length <= n ? s : `${s.slice(0, n - 1)}…`;

/** Every model as a box with its fields, and a line for each reference. Drag
 * to move around, scroll to zoom, click a model to open it. */
export function Graph({
  design,
  show,
  onShow,
  selected,
  onSelect,
  children,
}: {
  design: Design;
  show: Show;
  onShow: (show: Show) => void;
  selected: string | null;
  onSelect: (name: string | null) => void;
  /** What stands over it at the right. */
  children?: React.ReactNode;
}) {
  const frame = React.useRef<HTMLDivElement>(null);
  const [size, setSize] = React.useState<Size>({ w: 0, h: 0 });
  /** None shows the whole graph, however the room for it changes. */
  const [moved, setMoved] = React.useState<View | null>(null);
  const [placed, setPlaced] = React.useState<
    Record<string, { x: number; y: number }>
  >({});
  /** To be brought to the middle once it is drawn. */
  const [goal, setGoal] = React.useState<string | null>(null);

  const layout = React.useMemo<Layout>(
    () => ({
      ...design.layout,
      nodes: design.layout.nodes.map((n) => ({ ...n, ...placed[n.name] })),
    }),
    [design.layout, placed],
  );
  const view = moved ?? fit(layout.nodes, size);

  React.useEffect(() => {
    const el = frame.current;
    if (!el) return;
    const watch = new ResizeObserver(() =>
      setSize({ w: el.clientWidth, h: el.clientHeight }),
    );
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  // React listens to the wheel without a say in whether the page scrolls.
  const zoom = React.useEffectEvent((e: WheelEvent) => {
    e.preventDefault();
    const box = frame.current?.getBoundingClientRect();
    if (!box) return;
    const by = Math.min(Math.max(1 - e.deltaY * 0.0015, 0.5), 2);
    setMoved(zoomAt(view, by, e.clientX - box.left, e.clientY - box.top));
  });
  const surface = React.useRef<SVGSVGElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    const el = surface.current;
    const hear = (e: WheelEvent) => zoom(e);
    el?.addEventListener("wheel", hear, { passive: false });
    return () => el?.removeEventListener("wheel", hear);
  }, []);

  const node = goal ? layout.nodes.find((n) => n.name === goal) : undefined;
  if (node && size.w > 0) {
    setGoal(null);
    setMoved(
      center(node, { ...view, zoom: Math.max(view.zoom, 0.8) }, size, CARD),
    );
  }

  function goTo(name: string) {
    if (!layout.nodes.some((n) => n.name === name))
      onShow({ built_in: true, generated: true });
    setGoal(name);
    onSelect(name);
  }

  function drag(e: React.PointerEvent, n?: Node) {
    if (e.button !== 0) return;
    e.stopPropagation();
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    const from = { x: e.clientX, y: e.clientY, view };
    let far = false;
    const move = (e: PointerEvent) => {
      const [x, y] = [e.clientX - from.x, e.clientY - from.y];
      if (!far && Math.abs(x) + Math.abs(y) <= 3) return;
      far = true;
      // The rest stays where it is while one box is moved.
      setMoved(
        n
          ? from.view
          : { ...from.view, x: from.view.x + x, y: from.view.y + y },
      );
      if (n)
        setPlaced((all) => ({
          ...all,
          [n.name]: {
            x: n.x + x / from.view.zoom,
            y: n.y + y / from.view.zoom,
          },
        }));
    };
    const stop = () => {
      el.removeEventListener("pointermove", move as EventListener);
      if (!far) onSelect(n?.name ?? null);
    };
    el.addEventListener("pointermove", move as EventListener);
    el.addEventListener("pointerup", stop, { once: true });
  }

  const middle = (by: number) =>
    setMoved(zoomAt(view, by, size.w / 2, size.h / 2));
  const involved = (e: Layout["edges"][number]) =>
    layout.nodes[e.from].name === selected ||
    layout.nodes[e.to].name === selected;
  // The selected model's own lines are drawn last.
  const edges = layout.edges.toSorted(
    (a, b) => Number(involved(a)) - Number(involved(b)),
  );

  return (
    <div
      ref={frame}
      className="@container relative size-full min-w-0 overflow-hidden bg-background"
    >
      {/* biome-ignore lint/a11y/noSvgWithoutTitle: the models in it have names */}
      <svg
        ref={surface}
        className="size-full cursor-grab touch-none select-none active:cursor-grabbing"
        onPointerDown={(e) => drag(e)}
      >
        <defs>
          <marker
            id="arrow"
            viewBox="0 0 8 9"
            refX="1"
            refY="4.5"
            markerWidth="8"
            markerHeight="9"
            markerUnits="userSpaceOnUse"
            orient="auto"
          >
            <path d="M0 0 8 4.5 0 9z" fill="context-stroke" />
          </marker>
        </defs>
        <g transform={`translate(${view.x} ${view.y}) scale(${view.zoom})`}>
          {edges.map((e) => {
            const on = involved(e);
            const line = curve(layout, e.from, e.to, e.row);
            return (
              <g
                key={`${e.from} ${e.row} ${e.to}`}
                className={on ? "text-link" : "text-muted-foreground"}
                opacity={selected && !on ? 0.2 : e.implicit ? 0.5 : 1}
              >
                <path
                  d={line.path}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={on ? 2.5 : 1.5}
                  strokeDasharray={e.implicit ? "5 4" : undefined}
                  markerEnd="url(#arrow)"
                />
                {view.zoom > 0.5 ? (
                  <text
                    x={line.middle.x}
                    y={line.middle.y}
                    fill="currentColor"
                    className="font-mono text-[11px]"
                  >
                    {e.label}
                  </text>
                ) : null}
              </g>
            );
          })}
          {layout.nodes.map((n) => (
            <Box
              key={n.name}
              node={n}
              plain={view.zoom <= 0.3}
              selected={n.name === selected}
              onPointerDown={(e) => drag(e, n)}
              onOpen={() => onSelect(n.name)}
            />
          ))}
        </g>
      </svg>
      <div className="absolute top-2 left-2 flex max-w-[calc(100%-9rem)] flex-wrap items-center gap-1 rounded-lg border bg-popover p-1">
        <Search models={design.models} onFind={goTo} />
        <Toggle
          label="Built-in"
          title="The models every app has: people, devices, memberships"
          on={show.built_in}
          onChange={(built_in) => onShow({ ...show, built_in })}
        />
        <Toggle
          label="Generated"
          title="The tables Proton derives: joins, grants, custom roles"
          on={show.generated}
          onChange={(generated) => onShow({ ...show, generated })}
        />
      </div>
      <ul className="absolute bottom-2 left-2 flex max-w-[calc(100%-12rem)] flex-wrap @max-[30rem]:hidden gap-x-3 gap-y-1 rounded-lg border bg-popover px-2 py-1 text-xs text-muted-foreground">
        {(
          [
            ["root", "Tenant"],
            ["scoped", "In a tenant"],
            ["global", "In none"],
            ["built_in", "Built-in"],
            ["generated", "Generated"],
          ] as const
        ).map(([kind, label]) => (
          <li key={kind} className="flex items-center gap-1.5">
            <span
              className={cn("size-2.5 rounded-sm bg-current", TONES[kind])}
            />
            {label}
          </li>
        ))}
        <li>┄ added by Proton</li>
      </ul>
      <div className="absolute right-2 bottom-2 flex items-center gap-1 rounded-lg border bg-popover p-1">
        <Button size="sm" variant="ghost" onClick={() => setMoved(null)}>
          Fit
        </Button>
        {Object.keys(placed).length > 0 ? (
          <Button
            size="sm"
            variant="ghost"
            title="Lay the models out again, forgetting where you dragged them"
            onClick={() => {
              setPlaced({});
              setMoved(null);
            }}
          >
            Arrange
          </Button>
        ) : null}
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="Zoom out"
          onClick={() => middle(1 / 1.2)}
        >
          <Minus />
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="Zoom in"
          onClick={() => middle(1.2)}
        >
          <Plus />
        </Button>
      </div>
      {children}
    </div>
  );
}

/** Finds a model by its name or a field's. Opening one draws the graph, its
 * card and its source again, so that waits until the typing rests. */
function Search({
  models,
  onFind,
}: {
  models: Models;
  onFind: (name: string) => void;
}) {
  const input = React.useRef<HTMLInputElement>(null);
  const [sought, setSought] = React.useState("");
  const [at, setAt] = React.useState(0);
  /** What was typed, until its first hit is opened. */
  const [due, setDue] = React.useState<string | null>(null);
  const hits = React.useMemo(() => found(models, sought), [models, sought]);

  React.useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (!finds(e)) return;
      e.preventDefault();
      input.current?.focus();
      input.current?.select();
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  }, []);

  function open(hit: number) {
    setDue(null);
    setAt(hit);
    if (hits[hit]) onFind(hits[hit]);
  }
  const rested = React.useEffectEvent(() => open(0));
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    if (due === null) return;
    const timer = setTimeout(() => rested(), REST);
    return () => clearTimeout(timer);
  }, [due]);

  return (
    <>
      <Input
        ref={input}
        type="search"
        title="Ctrl+F or /"
        aria-label="Find a model or field"
        placeholder="Find a model or field"
        className="h-8 w-48"
        value={sought}
        onChange={(e) => {
          setSought(e.target.value);
          setAt(0);
          setDue(e.target.value);
        }}
        onKeyDown={(e) => {
          // Escape closes the card, which is not to open after it.
          if (e.key === "Escape") setDue(null);
          if (e.key !== "Enter" || hits.length === 0) return;
          const by = e.shiftKey ? hits.length - 1 : 1;
          open(due === null ? (at + by) % hits.length : 0);
        }}
      />
      {sought.trim() ? (
        <output className="px-1 text-xs text-muted-foreground">
          {hits.length > 0 ? `${at + 1} of ${hits.length}` : "None"}
        </output>
      ) : null}
    </>
  );
}

function Toggle({
  label,
  title,
  on,
  onChange,
}: {
  label: string;
  title: string;
  on: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <Button
      size="sm"
      variant="ghost"
      title={title}
      aria-pressed={on}
      className="aria-pressed:bg-tint aria-pressed:text-link"
      onClick={() => onChange(!on)}
    >
      {label}
    </Button>
  );
}

function Box({
  node: n,
  plain,
  selected,
  onPointerDown,
  onOpen,
}: {
  node: Node;
  /** Too small to read: the box alone. */
  plain: boolean;
  selected: boolean;
  onPointerDown: (e: React.PointerEvent) => void;
  onOpen: () => void;
}) {
  const tags = [
    n.principal ? "principal" : null,
    n.rules > 0 ? `${n.rules} ${n.rules === 1 ? "rule" : "rules"}` : null,
    n.made === "project" ? null : n.origin,
  ].filter(Boolean);
  return (
    // biome-ignore lint/a11y/useSemanticElements: a drawing has no buttons
    <g
      role="button"
      tabIndex={0}
      aria-label={n.name}
      aria-pressed={selected}
      transform={`translate(${n.x} ${n.y})`}
      className={cn("group cursor-pointer outline-none", TONES[tone(n)])}
      onPointerDown={onPointerDown}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        onOpen();
      }}
    >
      <rect
        width={WIDTH}
        height={n.h}
        rx={8}
        strokeWidth={selected ? 2.5 : 1}
        strokeDasharray={n.made === "generated" ? "5 4" : undefined}
        className={cn(
          "fill-card group-focus-visible:stroke-ring",
          selected ? "stroke-foreground" : "stroke-current",
        )}
      />
      <path
        d={`M1 ${HEADER}V8a7 7 0 0 1 7-7h${WIDTH - 16}a7 7 0 0 1 7 7V${HEADER}z`}
        fill="currentColor"
        opacity={0.15}
      />
      {plain ? null : (
        <>
          <text
            x={10}
            y={20}
            className="fill-foreground text-[13px] font-semibold"
          >
            {n.name}
          </text>
          <text
            x={WIDTH - 10}
            y={19}
            textAnchor="end"
            className="fill-muted-foreground text-[10.5px]"
          >
            {tags.join(" · ")}
          </text>
          {n.fields.map((f, i) => (
            <g
              key={f.name}
              className="font-mono text-[11.5px]"
              transform={`translate(0 ${HEADER + 15 + i * ROW})`}
              opacity={f.implicit ? 0.55 : 1}
            >
              <text x={10} className="fill-foreground">
                {clip(f.name, 18)}
              </text>
              <text
                x={WIDTH - 10}
                textAnchor="end"
                className="fill-muted-foreground"
              >
                {clip(f.ty, 18)}
              </text>
            </g>
          ))}
        </>
      )}
    </g>
  );
}
