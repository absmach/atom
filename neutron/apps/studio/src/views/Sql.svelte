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
        <h3>Tables</h3>
        <pre class="card">{data.ddl}</pre>
      </div>
      <div>
        <h3>Row filters</h3>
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

  <h3>SQLite sandbox <span class="muted">(tables + fixtures from access.tests.toml, fresh for each query)</span></h3>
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
</style>
