<script>
  import { api, ent } from '../lib/api.js';
  import Trace from '../lib/Trace.svelte';
  import World from '../lib/World.svelte';

  let { project, version } = $props();
  let data = $state(null);
  let error = $state('');
  let open = $state(null);

  let form = $state({ caller: 'user:10', tenant: 1, model: '', id: 1, action: 'read', field: '' });
  let explained = $state(null);
  let eerror = $state('');

  async function load() {
    try {
      data = await api.tests();
      error = '';
    } catch (e) {
      error = e.message;
    }
  }
  $effect(() => {
    version;
    load();
  });

  async function explain() {
    try {
      explained = await api.explain({ ...form, tenant: form.tenant === '' ? null : Number(form.tenant), id: Number(form.id) });
      eerror = '';
    } catch (e) {
      eerror = e.message;
      explained = null;
    }
  }

  function fromCase(c) {
    form = { caller: c.caller, tenant: c.tenant, model: c.model, id: c.id, action: c.action, field: c.field ?? '' };
    explain();
  }
</script>

<div class="wrap">
  <section>
    <h2>Cases <span class="muted">· Cedar, the policy IR evaluator, and generated SQL on SQLite</span></h2>
    {#if error}<div class="card bad">{error}</div>{/if}
    {#if data && !data.results.length}<p class="muted">No access.tests.toml in this project.</p>{/if}
    {#if data}
      <table>
        <thead><tr><th></th><th>caller</th><th>request</th><th>expect</th><th>Cedar</th><th>evaluator</th><th>SQL</th><th></th></tr></thead>
        <tbody>
          {#each data.results as r, i}
            {@const s = data.sql[i]}
            <tr>
              <td class={r.passed && s?.sql_allowed === r.decision.allowed ? 'ok' : 'bad'}>
                {r.passed && s?.sql_allowed === r.decision.allowed ? '✓' : '✗'}
              </td>
              <td class="mono">{r.case.caller}</td>
              <td class="mono">{r.case.action} {r.case.model}{r.case.field ? '.' + r.case.field : ''}#{r.case.id}</td>
              <td>{r.case.expect ? 'allow' : 'deny'}</td>
              <td class={r.cedar.allowed === r.case.expect ? 'ok' : 'bad'} title={r.cedar.reasons.join(', ')}>{r.cedar.allowed ? 'allow' : 'deny'}</td>
              <td class={r.decision.allowed === r.case.expect ? 'ok' : 'bad'}>{r.decision.allowed ? 'allow' : 'deny'}</td>
              <td class={s?.sql_allowed === r.decision.allowed ? 'ok' : 'bad'}>{s ? (s.sql_allowed ? 'allow' : 'deny') : '–'}</td>
              <td>
                <button onclick={() => (open = open === i ? null : i)}>trace</button>
                <button onclick={() => fromCase(r.case)}>explain</button>
              </td>
            </tr>
            {#if r.case.why}<tr><td></td><td colspan="7" class="muted small">{r.case.why}</td></tr>{/if}
            {#if open === i}
              <tr><td></td><td colspan="7"><Trace trace={r.decision.trace} /><pre class="sql">{s?.sql}</pre></td></tr>
            {/if}
          {/each}
        </tbody>
      </table>
      <h3>Fixtures</h3>
      <World world={data.world} />
    {/if}
  </section>

  <section class="side">
    <h2>Explain a decision</h2>
    <div class="form">
      <label>caller <input bind:value={form.caller} placeholder="user:10" /></label>
      <label>tenant <input bind:value={form.tenant} /></label>
      <label>model
        <select bind:value={form.model}>
          {#each Object.keys(project.schema?.models ?? {}) as m}<option>{m}</option>{/each}
        </select>
      </label>
      <label>id <input bind:value={form.id} /></label>
      <label>action
        <select bind:value={form.action}>
          {#each ['read', 'create', 'update', 'delete'] as a}<option>{a}</option>{/each}
        </select>
      </label>
      <label>field <input bind:value={form.field} placeholder="(whole record)" /></label>
      <button class="primary" onclick={explain}>Explain</button>
    </div>
    {#if eerror}<div class="card bad">{eerror}</div>{/if}
    {#if explained}
      {@const q = explained.request}
      <p>
        <b class="mono">{ent(q.caller)}</b> in tenant {q.tenant} · {q.member ? 'member' : 'not a member'} ·
        roles <span class="mono">{q.roles.join(', ') || 'none'}</span>
      </p>
      <div class="card">
        <div class={explained.decision.allowed ? 'ok' : 'bad'}><b>{explained.decision.allowed ? 'ALLOWED' : 'DENIED'}</b></div>
        {#if explained.cedar}
          <div class="small">
            Cedar: <b>{explained.cedar.allowed ? 'allow' : 'deny'}</b>
            {#if !explained.cedar.reached_cedar}· tenant or membership check failed first
            {:else if explained.cedar.reasons.length}· by <span class="mono">{explained.cedar.reasons.join(', ')}</span>
            {:else}· no policy applies{/if}
            {#if explained.cedar.errors.length}· errors: {explained.cedar.errors.join('; ')}{/if}
          </div>
        {/if}
        <Trace trace={explained.decision.trace} />
      </div>
    {/if}
  </section>
</div>

<style>
  .wrap { display: grid; grid-template-columns: 1fr 440px; height: 100%; }
  section { padding: 16px 20px; overflow: auto; }
  .side { border-left: 1px solid var(--line); background: var(--panel); }
  .form { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; margin-bottom: 12px; }
  .form label { display: grid; gap: 2px; font-size: 12px; color: var(--muted); }
  .small { font-size: 12px; }
  .sql { margin-top: 8px; color: var(--muted); }
</style>
