<script>
  import { api, ent } from '../lib/api.js';
  import Trace from '../lib/Trace.svelte';
  import World from '../lib/World.svelte';
  import { desktop, agent, ask, fixRequest } from '../lib/agent.svelte.js';

  let { project, version } = $props();
  let data = $state(null);
  let error = $state('');
  let running = $state(false);
  let selected = $state(null);
  let filter = $state('all');
  let showSmt = $state(false);

  async function run() {
    running = true;
    try {
      data = await api.prove();
      error = '';
      if (!selected || !data.findings.find((f) => f.id === selected)) {
        selected = data.findings.find((f) => f.status === 'refuted')?.id ?? data.findings[0]?.id;
      }
    } catch (e) {
      error = e.message;
    }
    running = false;
  }

  $effect(() => {
    version;
    run();
  });

  const order = { refuted: 0, unknown: 1, skipped: 2, proved: 3 };
  const findings = $derived(
    (data?.findings ?? [])
      .filter((f) => filter === 'all' || f.status === filter)
      .toSorted((a, b) => order[a.status] - order[b.status])
  );
  const counts = $derived(
    (data?.findings ?? []).reduce((c, f) => ({ ...c, [f.status]: (c[f.status] ?? 0) + 1 }), {})
  );
  const cur = $derived(data?.findings.find((f) => f.id === selected));
</script>

<div class="wrap">
  <section class="list">
    <div class="bar">
      <button class="primary" onclick={run} disabled={running}>{running ? 'Proving…' : 'Prove again'}</button>
      <select bind:value={filter}>
        <option value="all">all ({data?.findings.length ?? 0})</option>
        <option value="refuted">refuted ({counts.refuted ?? 0})</option>
        <option value="proved">proved ({counts.proved ?? 0})</option>
        <option value="unknown">unknown ({counts.unknown ?? 0})</option>
        <option value="skipped">skipped ({counts.skipped ?? 0})</option>
      </select>
    </div>
    {#if data}
      <div class="summary muted">
        <span class="ok">{counts.proved ?? 0} proved</span> ·
        <span class="bad">{counts.refuted ?? 0} refuted</span> ·
        <span class="warn">{counts.unknown ?? 0} unknown</span>
        <div class="small">{data.solver}</div>
      </div>
    {/if}
    {#if error}<div class="card bad">{error}</div>{/if}
    {#each findings as f}
      <button class="item" class:active={f.id === selected} onclick={() => (selected = f.id)}>
        <span class="pill {f.status}">{f.status}</span>
        <span class="title">{f.title}</span>
        <span class="muted small">{f.group} · {f.property} · {f.millis} ms</span>
      </button>
    {/each}
  </section>

  <section class="detail">
    {#if cur}
      <h2><span class="pill {cur.status}">{cur.status}</span> {cur.title}</h2>
      <p>{cur.message}</p>
      <div class="muted small mono">{cur.id}</div>
      {#if desktop && (cur.status === 'refuted' || cur.status === 'unknown')}
        <p>
          <button disabled={!agent.id} onclick={() => ask(fixRequest(cur))}>Ask the agent to fix this</button>
          {#if !agent.id}<span class="muted small">start Claude Code or Codex in the agent pane first</span>{/if}
        </p>
      {/if}

      {#if cur.counterexample}
        {@const cx = cur.counterexample}
        {@const d = cx.decoded}
        <h3>{cur.status === 'refuted' ? 'Counterexample' : 'Example'}</h3>
        <div class="card">
          <div>
            Caller <b class="mono">{ent(d.req.caller)}</b>
            in tenant <b class="mono">{d.req.tenant}</b>
            · {d.req.member ? 'member' : 'not a member'}
            · roles <span class="mono">{d.req.roles.length ? d.req.roles.join(', ') : 'none'}</span>
            {#if JSON.stringify(d.req2.roles) !== JSON.stringify(d.req.roles)}
              → later only <span class="mono">{d.req2.roles.length ? d.req2.roles.join(', ') : 'no roles'}</span>
            {/if}
          </div>
          <h3>Records</h3>
          <World world={d.world} />
          {#if d.after}
            <h3>After the write</h3>
            <World world={d.after} before={d.world} />
          {/if}
        </div>

        <h3>
          Replay through the evaluator ·
          {#if cx.replay_agrees}<span class="ok">agrees with the solver</span>
          {:else}<span class="bad">disagrees: encoding bug, please report</span>{/if}
          · Cedar
          {#if cx.cedar_agrees}<span class="ok">agrees</span>
          {:else}<span class="bad">disagrees: translation bug, please report</span>{/if}
        </h3>
        {#each cx.steps as s}
          <div class="card step">
            <div class="steph">
              <b>{s.label}</b>
              <span class={s.decision.allowed ? 'ok' : 'bad'}>{s.decision.allowed ? 'allowed' : 'denied'}</span>
            </div>
            {#if s.cedar}
              <div class="muted">
                Cedar: {s.cedar.allowed ? 'allow' : 'deny'}
                {#if !s.cedar.reached_cedar}(tenant guard){:else if s.cedar.reasons.length}by {s.cedar.reasons.join(', ')}{/if}
                {#if s.cedar.errors.length}· errors: {s.cedar.errors.join('; ')}{/if}
              </div>
            {/if}
            <Trace trace={s.decision.trace} />
          </div>
        {/each}
      {/if}

      <h3>
        SMT-LIB query
        <button onclick={() => (showSmt = !showSmt)}>{showSmt ? 'hide' : 'show'}</button>
      </h3>
      {#if showSmt}<pre class="card smt">{cur.smt}</pre>{/if}
    {:else if running}
      <div class="muted">Running the solver…</div>
    {/if}
  </section>
</div>

<style>
  .wrap { display: grid; grid-template-columns: 420px 1fr; height: 100%; }
  .list { border-right: 1px solid var(--line); overflow: auto; padding: 12px; display: flex; flex-direction: column; gap: 6px; }
  .bar { display: flex; gap: 8px; }
  .summary { padding: 4px 2px 8px; font-size: 13px; }
  .item {
    display: grid; grid-template-columns: auto 1fr; gap: 2px 8px; text-align: left;
    background: var(--panel); padding: 8px 10px;
  }
  .item .small { grid-column: 2; }
  .item.active { border-color: var(--accent); }
  .title { font-weight: 500; }
  .detail { overflow: auto; padding: 18px 24px; }
  .small { font-size: 12px; }
  .step { margin-bottom: 8px; }
  .steph { display: flex; justify-content: space-between; margin-bottom: 6px; }
  .smt { max-height: 480px; overflow: auto; font-size: 11.5px; }
</style>
