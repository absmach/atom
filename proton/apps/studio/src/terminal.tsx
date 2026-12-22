import { FitAddon } from "@xterm/addon-fit";
import { type ITheme, Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useTheme } from "next-themes";
import * as React from "react";
import { token } from "./server";

/** Claude Code and Codex begin their window's name with a spinner while they
 * work, and only then. */
export function atWork(title: string) {
  return /^[\u2800-\u28ff◐◑◒◓]/u.test(title);
}

/** The name without the marks before it. */
export function bareTitle(title: string) {
  return title.replace(/^[^\p{L}\p{N}]+/u, "");
}

const THEMES: Record<"light" | "dark", ITheme> = {
  light: {
    background: "#ffffff",
    foreground: "#1b1b25",
    cursor: "#4530d4",
    selectionBackground: "#d9d4ff",
    // The usual ones are too light to read on white.
    yellow: "#8a6100",
    brightYellow: "#7a5600",
    green: "#1a7f37",
    brightGreen: "#116329",
    cyan: "#0a7080",
    brightCyan: "#075f6d",
    white: "#5c5c6b",
    brightWhite: "#3a3a46",
  },
  dark: {
    background: "#12121c",
    foreground: "#e6e6ef",
    cursor: "#9d8fff",
    selectionBackground: "#3a3470",
  },
};

export function TerminalView({
  id,
  shown,
  onTitle,
}: {
  id: number;
  shown: boolean;
  onTitle: (title: string) => void;
}) {
  const { resolvedTheme } = useTheme();
  const theme = THEMES[resolvedTheme === "dark" ? "dark" : "light"];
  const at = React.useRef<HTMLDivElement>(null);
  const terminal = React.useRef<Terminal>(null);
  const titled = React.useEffectEvent(onTitle);
  const themed = React.useEffectEvent(() => theme);

  // biome-ignore lint/correctness/useExhaustiveDependencies: effect events
  React.useEffect(() => {
    if (!at.current) return;
    const term = new Terminal({
      fontFamily: '"JetBrains Mono Variable", monospace',
      fontSize: 13,
      scrollback: 5000,
      theme: themed(),
    });
    terminal.current = term;
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(at.current);
    term.onTitleChange((title) => titled(title));

    let socket: WebSocket | undefined;
    let again: ReturnType<typeof setTimeout> | undefined;
    let over = false;
    const say = (what: string | Uint8Array<ArrayBuffer>) => {
      if (socket?.readyState === WebSocket.OPEN) socket.send(what);
    };
    const connect = () => {
      const url = `ws://${location.host}/api/terminals/${id}/socket`;
      socket = new WebSocket(url, ["proton.terminal", `proton.token.${token}`]);
      socket.binaryType = "arraybuffer";
      let first = true;
      socket.onopen = () => say(JSON.stringify([term.cols, term.rows]));
      socket.onmessage = (e: MessageEvent<ArrayBuffer>) => {
        // What was printed so far comes first, whole.
        if (first) term.reset();
        first = false;
        term.write(new Uint8Array(e.data));
      };
      socket.onclose = () => {
        if (!over) again = setTimeout(connect, 1000);
      };
    };
    connect();

    const bytes = new TextEncoder();
    term.onData((text) => say(bytes.encode(text)));
    term.onBinary((text) =>
      say(Uint8Array.from(text, (c) => c.charCodeAt(0) & 255)),
    );
    term.onResize(({ cols, rows }) => say(JSON.stringify([cols, rows])));
    const sizes = new ResizeObserver(() => {
      // Nothing to fit into while another is shown.
      if (at.current?.offsetParent) fit.fit();
    });
    sizes.observe(at.current);
    return () => {
      over = true;
      clearTimeout(again);
      sizes.disconnect();
      socket?.close();
      term.dispose();
      terminal.current = null;
    };
  }, [id]);

  React.useEffect(() => {
    if (terminal.current) terminal.current.options.theme = theme;
  }, [theme]);
  React.useEffect(() => {
    if (shown) terminal.current?.focus();
  }, [shown]);

  return <div ref={at} className="h-full overflow-hidden p-2 pr-0" />;
}

/** The path of a terminal in a window of its own. */
export const poppedPath = (id: number) => `/terminal/${id}`;

/** The terminal a window of its own shows, by its path; null for Studio. */
export function poppedTerminal(path: string): number | null {
  const m = /^\/terminal\/(\d+)$/.exec(path);
  return m ? Number(m[1]) : null;
}

/** A terminal in a window of its own, named as its program names it. */
export function TerminalWindow({ id }: { id: number }) {
  const onTitle = React.useCallback((title: string) => {
    document.title = `${bareTitle(title) || "Terminal"} · Proton Studio`;
  }, []);
  return (
    <main className="h-dvh bg-background">
      <TerminalView id={id} shown onTitle={onTitle} />
    </main>
  );
}
