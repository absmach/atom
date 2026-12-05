<script>
  import { onMount } from 'svelte';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import '@xterm/xterm/css/xterm.css';
  import { agent, listen, start, stop, write, resize } from '../lib/agent.svelte.js';

  let { side = 'right', collapsed = false, onswap, oncollapse, onclose } = $props();
  const agents = [
    ['claude', 'Claude Code'],
    ['codex', 'Codex']
  ];
  let kind = $state('claude');
  let el;
  let term;
  let fit;

  onMount(() => {
    term = new Terminal({
      fontFamily: "ui-monospace, 'JetBrains Mono', Menlo, monospace",
      fontSize: 13,
      cursorBlink: true,
      theme: { background: '#0f1115', foreground: '#e6e9ef' }
    });
    fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    fit.fit();
    term.onData((d) => write(d));
    const ro = new ResizeObserver(() => {
      // Collapsed: keep the terminal's size, so the agent does not redraw
      // for a pane nobody sees.
      if (!el.clientWidth || !el.clientHeight) return;
      fit.fit();
      resize(term.cols, term.rows);
    });
    ro.observe(el);
    const unlisten = [
      listen('agent-output', (p) => p.id === agent.id && term.write(p.data)),
      listen('agent-exit', (id) => {
        if (id === agent.id) {
          agent.id = null;
          term.write('\r\n\x1b[90m[agent ended]\x1b[0m\r\n');
        }
      })
    ];
    return () => {
      ro.disconnect();
      unlisten.forEach((u) => u.then((f) => f()));
      term.dispose();
    };
  });

  async function run() {
    term.reset();
    fit.fit();
    // Start at the bottom row, so the agent's prompt sits at the bottom of
    // the pane, as in a chat, and its output scrolls up.
    term.write('\r\n'.repeat(Math.max(term.rows - 1, 0)));
    await start(kind, term.cols, term.rows);
    term.focus();
  }

  async function close() {
    if (agent.id) await stop();
    onclose?.();
  }
</script>

<div class="agent" class:collapsed class:left={side === 'left'}>
  {#if collapsed}
    <button class="strip" onclick={oncollapse} title="Expand the agent pane">
      <span>{side === 'right' ? '«' : '»'}</span>
      <span class="vert">Agent</span>
      {#if agent.id}<span class="live" title="running">●</span>{/if}
    </button>
  {/if}
  <div class="bar">
    <select bind:value={kind} disabled={!!agent.id} aria-label="Agent">
      {#each agents as [id, label]}<option value={id}>{label}</option>{/each}
    </select>
    {#if agent.id}
      <span class="live">● running</span>
    {:else}
      <button class="start" onclick={run}>Start</button>
    {/if}
    <span class="muted small hint">Neutron's tools are connected over MCP</span>
    <button class="icon" onclick={onswap} title={side === 'right' ? 'Move to the left' : 'Move to the right'}>⇄</button>
    <button class="icon" onclick={oncollapse} title="Collapse; the agent keeps running">{side === 'right' ? '»' : '«'}</button>
    <button class="close" onclick={close} title="Stop the agent and close">✕</button>
  </div>
  {#if agent.error}<div class="bad small err">{agent.error}</div>{/if}
  <div class="term" bind:this={el}></div>
</div>

<style>
  .agent { display: grid; grid-template-rows: auto auto 1fr; grid-template-columns: minmax(0, 1fr); height: 100%; overflow: hidden; border-left: 1px solid var(--line); background: var(--bg); }
  .agent.left { border-left: 0; border-right: 1px solid var(--line); }
  .agent.collapsed { grid-template-rows: 1fr; }
  .agent.collapsed .bar, .agent.collapsed .err, .agent.collapsed .term { display: none; }
  .strip { display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 10px 0; border: 0; border-radius: 0; background: var(--panel); color: var(--muted); }
  .strip:hover { color: var(--text); }
  .vert { writing-mode: vertical-rl; letter-spacing: .08em; font-size: 12px; }
  .icon { flex: none; padding: 2px 8px; }
  .bar { display: flex; gap: 8px; align-items: center; padding: 6px 10px; border-bottom: 1px solid var(--line); background: var(--panel); }
  select { background: var(--panel-2); border: 1px solid var(--line); border-radius: 6px; padding: 4px 8px; }
  .start { background: var(--accent); border-color: var(--accent); color: #0f1115; font-weight: 600; }
  .live { color: var(--ok); font-size: 12px; }
  .hint { flex: 1 1 0; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .close { flex: none; background: var(--bad); border-color: var(--bad); color: #fff; font-weight: 700; padding: 2px 10px; }
  .close:hover { filter: brightness(1.1); }
  .err { padding: 6px 10px; }
  .term { min-height: 0; min-width: 0; overflow: hidden; padding: 6px; }
</style>
