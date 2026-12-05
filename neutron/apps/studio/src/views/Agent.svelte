<script>
  import { onMount } from 'svelte';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import '@xterm/xterm/css/xterm.css';
  import { agent, listen, start, stop, write, resize } from '../lib/agent.svelte.js';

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

  async function run(kind) {
    term.reset();
    fit.fit();
    await start(kind, term.cols, term.rows);
    term.focus();
  }
</script>

<div class="agent">
  <div class="bar">
    <b>Agent</b>
    <button class:active={agent.kind === 'claude' && agent.id} onclick={() => run('claude')}>Claude Code</button>
    <button class:active={agent.kind === 'codex' && agent.id} onclick={() => run('codex')}>Codex</button>
    {#if agent.id}<button onclick={stop}>Stop</button>{/if}
    <span class="muted small">Neutron's tools are connected over MCP</span>
  </div>
  {#if agent.error}<div class="bad small err">{agent.error}</div>{/if}
  <div class="term" bind:this={el}></div>
</div>

<style>
  .agent { display: grid; grid-template-rows: auto auto 1fr; height: 100%; border-left: 1px solid var(--line); background: var(--bg); }
  .bar { display: flex; gap: 8px; align-items: center; padding: 6px 10px; border-bottom: 1px solid var(--line); background: var(--panel); }
  .bar button.active { border-color: var(--accent); color: var(--accent); }
  .err { padding: 6px 10px; }
  .term { min-height: 0; padding: 6px; }
</style>
