<script>
  import { onMount } from 'svelte';
  import { api, onChange } from './lib/api.js';
  import Model from './views/Model.svelte';
  import Proofs from './views/Proofs.svelte';
  import Matrix from './views/Matrix.svelte';
  import Sql from './views/Sql.svelte';
  import Tests from './views/Tests.svelte';
  import Source from './views/Source.svelte';
  import Cedar from './views/Cedar.svelte';

  const tabs = [
    ['model', 'Model'],
    ['proofs', 'Proofs'],
    ['matrix', 'Matrix'],
    ['sql', 'SQL'],
    ['tests', 'Tests & explain'],
    ['cedar', 'Cedar'],
    ['source', 'Source']
  ];
  let tab = $state(location.hash.slice(1) || 'model');
  let project = $state(null);
  let error = $state('');
  // Bumped on every reload so views refresh their own data.
  let version = $state(0);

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

<div class="shell">
  <header>
    <div class="brand">
      <span class="logo">◉</span> Neutron <span class="muted">Studio</span>
    </div>
    <nav>
      {#each tabs as [id, label]}
        <button class:active={tab === id} onclick={() => go(id)}>{label}</button>
      {/each}
    </nav>
    <div class="status">
      {#if project}
        {#if project.diagnostics.length}
          <button class="bad-btn" onclick={() => go('source')}>{project.diagnostics.length} problem(s)</button>
        {:else}
          <span class="ok">● compiles</span>
        {/if}
        <span class="muted mono root" title={project.root}>{project.root.split('/').slice(-2).join('/')}</span>
      {/if}
    </div>
  </header>

  <main>
    {#if error}
      <div class="card bad">Cannot reach the Neutron server: {error}</div>
    {:else if !project}
      <div class="muted pad">Loading…</div>
    {:else if tab === 'model'}
      <Model {project} />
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
    {:else if tab === 'source'}
      <Source {project} onsaved={reload} />
    {/if}
  </main>
</div>

<style>
  .shell { display: grid; grid-template-rows: auto 1fr; height: 100%; }
  header {
    display: flex; align-items: center; gap: 24px;
    padding: 8px 16px; border-bottom: 1px solid var(--line); background: var(--panel);
  }
  .brand { font-weight: 700; letter-spacing: .02em; }
  .logo { color: var(--accent); }
  nav { display: flex; gap: 4px; }
  nav button { background: transparent; border-color: transparent; color: var(--muted); }
  nav button.active { color: var(--text); background: var(--panel-2); border-color: var(--line); }
  .status { margin-left: auto; display: flex; gap: 12px; align-items: center; font-size: 13px; }
  .bad-btn { color: var(--bad); border-color: var(--bad); }
  .root { max-width: 260px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  main { min-height: 0; overflow: auto; }
  .pad { padding: 20px; }
</style>
