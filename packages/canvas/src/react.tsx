"use client";

import * as React from "react";
import type {
  AtomCanvas,
  Element,
  Lock,
  Mode,
  Pin,
  Tile,
  ToPage,
} from "./board";
import "./board";

export type { AtomCanvas, Element, Lock, Mode, Pin, Tile, ToPage };

type Events = {
  onSelect?: (key: string | null) => void;
  onPick?: (key: string, element: Element) => void;
  onPin?: (key: string) => void;
  onReady?: (key: string, path: string, marks: boolean) => void;
  onMoved?: (key: string, path: string) => void;
  onZoom?: (zoom: number) => void;
  /** Where the board is, as it moves: once a frame at most. */
  onView?: (view: { x: number; y: number; zoom: number }) => void;
  /** The page's half of the canvas speaks another version than the board. */
  onOutdated?: (key: string, page: number | null, board: number) => void;
};

/** The board, for React. Its element is the ref, for what props do not say. */
export const Canvas = React.forwardRef<
  AtomCanvas,
  {
    tiles: Tile[];
    token: string;
    size: [number, number];
    mode: Mode;
    locked?: Lock;
    pins: Pin[];
    selected: string | null;
    capacity?: number;
    className?: string;
    label: string;
  } & Events
>(function Canvas(
  {
    tiles,
    token,
    size,
    mode,
    locked = null,
    pins,
    selected,
    capacity,
    className,
    label,
    ...on
  },
  ref,
) {
  const el = React.useRef<AtomCanvas>(null);
  React.useImperativeHandle(ref, () => el.current as AtomCanvas);
  const events = React.useRef(on);
  events.current = on;
  React.useLayoutEffect(() => {
    const c = el.current;
    if (!c) return;
    c.token = token;
    c.size = size;
    if (capacity) c.capacity = capacity;
    c.tiles = tiles;
  }, [tiles, token, size, capacity]);
  React.useLayoutEffect(() => {
    if (el.current) el.current.mode = mode;
  }, [mode]);
  React.useLayoutEffect(() => {
    if (el.current) el.current.locked = locked;
  }, [locked]);
  React.useLayoutEffect(() => {
    if (el.current) el.current.pins = pins;
  }, [pins]);
  React.useLayoutEffect(() => {
    if (el.current) el.current.selected = selected;
  }, [selected]);
  React.useEffect(() => {
    const c = el.current;
    if (!c) return;
    const detail = (e: Event) => (e as CustomEvent).detail;
    const handlers: [string, (e: Event) => void][] = [
      ["select", (e) => events.current.onSelect?.(detail(e).key)],
      [
        "pick",
        (e) => events.current.onPick?.(detail(e).key, detail(e).element),
      ],
      ["pin", (e) => events.current.onPin?.(detail(e).key)],
      [
        "ready",
        (e) =>
          events.current.onReady?.(
            detail(e).key,
            detail(e).path,
            detail(e).marks,
          ),
      ],
      ["moved", (e) => events.current.onMoved?.(detail(e).key, detail(e).path)],
      ["zoom", (e) => events.current.onZoom?.(detail(e).zoom)],
      ["view", (e) => events.current.onView?.(detail(e))],
      [
        "outdated",
        (e) =>
          events.current.onOutdated?.(
            detail(e).key,
            detail(e).page,
            detail(e).board,
          ),
      ],
    ];
    for (const [type, h] of handlers) c.addEventListener(type, h);
    return () => {
      for (const [type, h] of handlers) c.removeEventListener(type, h);
    };
  }, []);
  return <atom-canvas ref={el} class={className} aria-label={label} />;
});

declare module "react" {
  namespace JSX {
    interface IntrinsicElements {
      "atom-canvas": React.DetailedHTMLProps<
        React.HTMLAttributes<AtomCanvas>,
        AtomCanvas
      > & { class?: string };
    }
  }
}
