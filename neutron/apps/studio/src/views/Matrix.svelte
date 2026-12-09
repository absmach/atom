<script>
  import { api } from '../lib/api.js';
  let { version } = $props();
  let data = $state(null);
  let error = $state('');
  let running = $state(false);

  async function run() {
    running = true;
    try {
      data = await api.matrix();
      error = '';
    } catch (e) {
      error = e.message;
    }
    running = false;
  }
  $effect(() => {
    version;
    run();
  });

  const byModel = $derived.by(() => {
    const out = {};
    for (const c of data?.cells ?? []) {
      out[c.model] ??= {};
      out[c.model][c.target] ??= {};
      out[c.model][c.target][c.role] = c;
    }
    return out;
  });
</script>

<div class="pad">
  <p class="muted">
    Each cell is decided by the solver over every possible record: <span class="ok">always</span> means
    a caller with exactly that role (and the roles it includes) is allowed on every record in their tenant,
    <span class="muted">never</span> means on none, otherwise the condition that decides it.
    {#if running}<span class="warn">computing…</span>{/if}
  </p>
  {#if error}<div class="card bad">{error}</div>{/if}
  {#each Object.entries(byModel) as [model, targets]}
    <div class="card block">
      <h2>{model}</h2>
      <table>
        <thead>
          <tr><th></th>{#each data.roles as r}<th>{r}</th>{/each}</tr>
        </thead>
        <tbody>
          {#each Object.entries(targets) as [t, roles]}
            <tr>
              <td class="mono">{t}</td>
              {#each data.roles as r}
                {@const c = roles[r]}
                <td class="cell {c?.kind}">
                  {#if c?.kind === 'conditional'}<span class="mono">{c.condition}</span>
                  {:else}{c?.kind}{/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/each}
</div>

<style>
  .pad { padding: 16px 20px; }
  .block { margin-bottom: 14px; }
  table { table-layout: fixed; }
  th:first-child { width: 150px; }
  .cell { font-size: 12px; }
  .cell.always { color: var(--ok); background: color-mix(in srgb, var(--ok) 10%, transparent); }
  .cell.never { color: var(--muted); }
  .cell.conditional { color: var(--info); }
  .cell.unknown { color: var(--warn); }
</style>
