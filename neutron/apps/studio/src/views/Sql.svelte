<script>
  import { api } from '../lib/api.js';
  let { project, version } = $props();
  let dialect = $state('postgres');
  let as = $state('');
  let data = $state(null);
  let error = $state('');
  let query = $state('');
  let result = $state(null);
  let qerror = $state('');
  // Migrations: the editable SQL. `open` is the file being edited.
  let open = $state(null);
  let text = $state('');
  let dirty = $state(false);
  let name = $state('');
  let note = $state('');
  const m = $derived(data?.migrations);

  async function load() {
    try {
      data = await api.sql(dialect, as);
      error = '';
    } catch (e) {
      error = e.message;
    }
  }
  $effect(() => {
    version;
    dialect;
    as;
    load();
  });

  function edit(f) {
    open = f.name;
    text = f.text;
    dirty = false;
  }

  async function saveFile() {
    try {
      await api.save(`${m.dir}/${open}`, text);
      dirty = false;
      note = `saved ${open}`;
    } catch (e) {
      note = e.message;
    }
  }

  async function generate() {
    try {
      const r = await api.migrate(dialect, name);
      note = r.wrote ? `wrote ${r.wrote}` : 'up to date';
      name = '';
      await load();
    } catch (e) {
      note = e.message;
    }
  }

  function changeText(c) {
    const lines = c.commented ? c.sql.split('\n').map((l) => (l.startsWith('--') ? l : `-- ${l}`)) : [c.sql];
    return (c.note ? `-- review: ${c.note}\n` : '') + lines.join('\n');
  }

  async function runQuery() {
    try {
      result = await api.query(query);
      qerror = '';
    } catch (e) {
      qerror = e.message;
      result = null;
    }
  }

  function tryFilter(f) {
    // The sandbox is SQLite; regenerate the statement for it with literal parameters.
    query = `-- ${f.model} ${f.target} (edit the parameters)\n` +
      f.sql.replaceAll(':caller_kind', "'user'").replaceAll(':caller', '10')
        .replaceAll(':tenant', '1').replaceAll(':now', '1700000000');
  }
</script>

<div class="pad">
  <div class="bar">
    <label>Dialect
      <select bind:value={dialect}>
        <option value="postgres">Postgres</option>
        <option value="sqlite">SQLite</option>
      </select>
    </label>
    <label>Fold roles as
      <select bind:value={as}>
        <option value="">(parameters)</option>
        {#each project.schema?.roles ?? [] as r}<option value={r}>{r}</option>{/each}
      </select>
    </label>
  </div>
  {#if error}<div class="card bad">{error}</div>{/if}
  {#if data}
    <div class="grid">
      <div>
        <h3>Tables <span class="muted small">· {m.dir}, yours to edit</span></h3>
        {#if note}<div class="muted small">{note}</div>{/if}
        {#if m.files.length}
          <div class="files">
            {#each m.files as f}
              <button class:active={open === f.name} onclick={() => !dirty && edit(f)} disabled={dirty && open !== f.name}>
                {f.name}{#if f.edited}<span class="warn" title="changed since Neutron wrote it"> ✎</span>{/if}
              </button>
            {/each}
          </div>
        {/if}
        {#if open}
          <div class="fbar">
            <b class="mono">{open}</b>
            {#if dirty}<span class="warn small">unsaved</span>{/if}
            <button class="primary" onclick={saveFile} disabled={!dirty}>Save</button>
            <button onclick={() => (open = null)} disabled={dirty}>Close</button>
          </div>
          <textarea class="mono sqlfile" wrap="off" bind:value={text} oninput={() => (dirty = true)} spellcheck="false"></textarea>
        {/if}
        {#if m.pending.length}
          <div class="card pending">
            <div class="fbar">
              <b>{m.pending.length} change(s) not in a migration yet</b>
              <input placeholder={m.files.length ? 'what it does' : 'init'} bind:value={name} />
              <button class="primary" onclick={generate}>{m.files.length ? 'Generate migration' : 'Create first migration'}</button>
            </div>
            <pre>{m.pending.map(changeText).join('\n\n')}</pre>
          </div>
        {:else}
          <div class="ok small">● the migrations match the schema</div>
        {/if}
        <details>
          <summary class="muted small">Tables as Neutron generates them now</summary>
          <pre class="card">{data.ddl}</pre>
        </details>
      </div>
      <div>
        <h3>Row filters <span class="muted small">· generated from the policies, as proved; not editable</span></h3>
        {#each data.filters as f}
          <div class="card f">
            <div class="fh"><b>{f.model}</b> <span class="mono">{f.target}</span>
              {#if dialect === 'sqlite' && as}<button onclick={() => tryFilter(f)}>try in sandbox</button>{/if}
            </div>
            <pre>{f.sql}</pre>
          </div>
        {/each}
      </div>
    </div>
  {/if}

  <h3>SQLite sandbox <span class="muted">(tables from migrations/sqlite when there are any, + fixtures from access.tests.toml, fresh for each query)</span></h3>
  <textarea class="mono q" rows="6" bind:value={query} placeholder="SELECT * FROM project"></textarea>
  <div><button class="primary" onclick={runQuery}>Run</button></div>
  {#if qerror}<div class="card bad">{qerror}</div>{/if}
  {#if result}
    <table class="card">
      <thead><tr>{#each result.columns as c}<th>{c}</th>{/each}</tr></thead>
      <tbody>
        {#each result.rows as r}<tr>{#each r as v}<td class="mono">{v}</td>{/each}</tr>{/each}
      </tbody>
    </table>
    <div class="muted">{result.rows.length} row(s)</div>
  {/if}
</div>

<style>
  .pad { padding: 16px 20px; }
  .bar { display: flex; gap: 16px; margin-bottom: 8px; }
  .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }
  .f { margin-bottom: 8px; }
  .fh { display: flex; gap: 8px; align-items: center; margin-bottom: 6px; }
  .fh button { margin-left: auto; }
  .q { width: 100%; margin-bottom: 6px; }
  .small { font-size: 12px; }
  .files { display: flex; flex-wrap: wrap; gap: 4px; margin: 6px 0; }
  .files button { font-family: var(--mono); font-size: 12px; padding: 3px 8px; background: transparent; }
  .files button.active { background: var(--panel-2); }
  .fbar { display: flex; gap: 8px; align-items: center; margin: 6px 0; }
  .fbar input { flex: 1; min-width: 0; }
  .sqlfile { width: 100%; height: 320px; font-size: 12.5px; }
  .pending { margin: 8px 0; border-color: var(--warn); }
  details { margin-top: 10px; }
</style>
