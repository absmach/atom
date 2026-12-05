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
  import { desktop, openProject, loadPrefs, savePrefs } from './lib/agent.svelte.js';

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
  // Where the agent pane sits and whether it is collapsed to a strip;
  // remembered by the app between launches.
  let side = $state('right');
  let collapsed = $state(false);
  let prefsLoaded = false;
  loadPrefs().then((p) => {
    side = p.agent?.side === 'left' ? 'left' : 'right';
    collapsed = !!p.agent?.collapsed;
    prefsLoaded = true;
  });
  $effect(() => {
    const agent = { side, collapsed };
    if (prefsLoaded) savePrefs({ agent });
  });

  function toggleAgent() {
    if (showAgent && !collapsed) {
      showAgent = false;
    } else {
      showAgent = true;
      collapsed = false;
    }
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

<div class="shell" class:with-agent={showAgent} class:agent-left={side === 'left'} class:collapsed>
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
    <aside class="agent-pane" hidden={!showAgent}>
      <Agent
        {side}
        {collapsed}
        onswap={() => (side = side === 'right' ? 'left' : 'right')}
        oncollapse={() => (collapsed = !collapsed)}
        onclose={() => (showAgent = false)}
      />
    </aside>
  {/if}
</div>

<style>
  .shell { display: grid; grid-template-rows: auto 1fr; grid-template-columns: 1fr; grid-template-areas: "head" "main"; height: 100%; }
  .shell.with-agent { grid-template-areas: "head head" "main agent"; grid-template-columns: minmax(0, 1fr) minmax(360px, 42%); }
  .shell.with-agent.agent-left { grid-template-areas: "head head" "agent main"; grid-template-columns: minmax(360px, 42%) minmax(0, 1fr); }
  .shell.with-agent.collapsed { grid-template-columns: minmax(0, 1fr) 36px; }
  .shell.with-agent.agent-left.collapsed { grid-template-columns: 36px minmax(0, 1fr); }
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
