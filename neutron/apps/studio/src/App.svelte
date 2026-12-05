<script>
  import { onMount } from 'svelte';
  import { api, onChange } from './lib/api.js';
  import Proofs from './views/Proofs.svelte';
  import Matrix from './views/Matrix.svelte';
  import Sql from './views/Sql.svelte';
  import Tests from './views/Tests.svelte';
  import Design from './views/Design.svelte';
  import Cedar from './views/Cedar.svelte';
  import Agent from './views/Agent.svelte';
  import { desktop, openProject } from './lib/agent.svelte.js';
  import { prefs, persist, clamp } from './lib/prefs.svelte.js';
  import Divider from './lib/Divider.svelte';

  // The input (Cedar, edited beside the model it describes), what Neutron
  // generates from it, and the checks.
  const groups = [
    ['', [['design', 'Source & model']]],
    ['Generated', [['cedar', 'Cedar'], ['sql', 'SQL']]],
    ['Checks', [['proofs', 'Proofs'], ['matrix', 'Matrix'], ['tests', 'Tests & explain']]]
  ];
  const known = groups.flatMap(([, t]) => t.map(([id]) => id));
  const start = location.hash.slice(1);
  let tab = $state(known.includes(start) ? start : 'design');
  let project = $state(null);
  let error = $state('');
  // Bumped on every reload so views refresh their own data.
  let version = $state(0);
  let showAgent = $state(desktop);
  const a = prefs.agent;
  let winWidth = $state(window.innerWidth);
  const agentWidth = $derived(clamp(a.width || Math.round(winWidth * 0.42), 320, Math.max(320, winWidth - 420)));
  // The columns of the views, the divider and the agent pane.
  const layout = $derived.by(() => {
    if (!showAgent) return { areas: '"head" "main"', cols: 'minmax(0, 1fr)' };
    if (a.collapsed) {
      return a.side === 'right'
        ? { areas: '"head head" "main agent"', cols: 'minmax(0, 1fr) 36px' }
        : { areas: '"head head" "agent main"', cols: '36px minmax(0, 1fr)' };
    }
    const w = `${agentWidth}px`;
    return a.side === 'right'
      ? { areas: '"head head head" "main div agent"', cols: `minmax(0, 1fr) 9px ${w}` }
      : { areas: '"head head head" "agent div main"', cols: `${w} 9px minmax(0, 1fr)` };
  });

  function toggleAgent() {
    if (showAgent && !a.collapsed) {
      showAgent = false;
    } else {
      showAgent = true;
      a.collapsed = false;
      persist();
    }
  }

  function dragAgent(x) {
    a.width = Math.round(a.side === 'right' ? window.innerWidth - x : x);
  }
  let openError = $state('');
  // A folder without a Cedar schema: offer to open a project instead.
  const empty = $derived(project?.diagnostics.some((d) => d.code === 'N0003'));

  async function open() {
    openError = '';
    try {
      await openProject();
    } catch (e) {
      openError = String(e);
    }
  }

  async function reload() {
    try {
      project = await api.project();
      error = '';
      version++;
    } catch (e) {
      error = e.message;
    }
  }

  function go(t) {
    tab = t;
    location.hash = t;
  }

  onMount(() => {
    reload();
    return onChange(reload);
  });
</script>

<svelte:window bind:innerWidth={winWidth} />

<div class="shell" style:grid-template-areas={layout.areas} style:grid-template-columns={layout.cols}>
  <header>
    <div class="brand">
      <span class="logo">◉</span> Neutron <span class="muted">Studio</span>
    </div>
    <nav>
      {#each groups as [group, tabs]}
        {#if group}<span class="group">{group}</span>{/if}
        {#each tabs as [id, label]}
          <button class:active={tab === id} onclick={() => go(id)}>{label}</button>
        {/each}
      {/each}
    </nav>
    {#if desktop}
      <button class:active={showAgent} onclick={toggleAgent}>Agent</button>
    {/if}
    <div class="status">
      {#if openError && !empty}<span class="bad" title={openError}>cannot open</span>{/if}
      {#if project && !empty}
        {#if project.diagnostics.length}
          <button class="bad-btn" onclick={() => go('design')}>{project.diagnostics.length} problem(s)</button>
        {:else}
          <span class="ok">● compiles</span>
        {/if}
        <span class="muted mono root" title={project.root}>{project.root.split('/').slice(-2).join('/')}</span>
      {/if}
      {#if desktop}
        <button onclick={open} title="Open another project folder">Open…</button>
      {/if}
    </div>
  </header>

  <main>
    {#if error}
      <div class="card bad">Cannot reach the Neutron server: {error}</div>
    {:else if !project}
      <div class="muted pad">Loading…</div>
    {:else if empty}
      <div class="welcome">
        <h2>Open a Neutron project</h2>
        <p class="muted">
          <code>{project.root}</code> has no Cedar schema. A project keeps its models in
          <code>schema/*.cedarschema</code> and its policies in <code>schema/*.cedar</code>.
        </p>
        {#if desktop}<button class="primary" onclick={open}>Open project…</button>{/if}
        {#if openError}<p class="bad small">{openError}</p>{/if}
      </div>
    {:else if tab === 'design'}
      <Design {project} onsaved={reload} />
    {:else if tab === 'proofs'}
      <Proofs {project} {version} />
    {:else if tab === 'matrix'}
      <Matrix {project} {version} />
    {:else if tab === 'sql'}
      <Sql {project} {version} />
    {:else if tab === 'tests'}
      <Tests {project} {version} />
    {:else if tab === 'cedar'}
      <Cedar {project} />
    {/if}
  </main>
  {#if desktop}
    {#if showAgent && !a.collapsed}
      <div class="div">
        <Divider
          ondrag={dragAgent}
          ondone={() => {
            a.width = agentWidth;
            persist();
          }}
          onswap={() => {
            a.side = a.side === 'right' ? 'left' : 'right';
            persist();
          }}
          title="Move the agent to the other side"
        />
      </div>
    {/if}
    <aside class="agent-pane" hidden={!showAgent}>
      <Agent
        side={a.side}
        collapsed={a.collapsed}
        oncollapse={() => {
          a.collapsed = !a.collapsed;
          persist();
        }}
        onclose={() => (showAgent = false)}
      />
    </aside>
  {/if}
</div>

<style>
  .shell { display: grid; grid-template-rows: auto 1fr; height: 100%; }
  .div { grid-area: div; min-height: 0; }
  header { grid-area: head; }
  main { grid-area: main; }
  .agent-pane { grid-area: agent; }
  .agent-pane { min-height: 0; min-width: 0; overflow: hidden; }
  .agent-pane[hidden] { display: none; }
  header {
    display: flex; align-items: center; gap: 24px;
    padding: 8px 16px; border-bottom: 1px solid var(--line); background: var(--panel);
  }
  .brand { font-weight: 700; letter-spacing: .02em; }
  .logo { color: var(--accent); }
  nav { display: flex; gap: 4px; align-items: center; }
  .group { margin: 0 2px 0 14px; padding-left: 12px; border-left: 1px solid var(--line); font-size: 11px; text-transform: uppercase; letter-spacing: .06em; color: var(--muted); }
  nav button { background: transparent; border-color: transparent; color: var(--muted); }
  nav button.active { color: var(--text); background: var(--panel-2); border-color: var(--line); }
  .status { margin-left: auto; display: flex; gap: 12px; align-items: center; font-size: 13px; }
  .bad-btn { color: var(--bad); border-color: var(--bad); }
  .root { max-width: 260px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  main { min-height: 0; overflow: auto; }
  .pad { padding: 20px; }
  .welcome { max-width: 560px; margin: 12vh auto; padding: 0 20px; }
  .welcome h2 { margin-bottom: 8px; }
</style>
