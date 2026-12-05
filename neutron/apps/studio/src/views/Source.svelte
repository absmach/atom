<script>
  import { api } from '../lib/api.js';
  let { project, onsaved } = $props();

  const files = $derived([
    ...project.sources.map((s) => ({ name: s.name, text: s.text })),
    { name: 'access.props.cedar', text: project.props ?? '' },
    { name: 'access.tests.toml', text: project.tests ?? '' }
  ]);
  let current = $state(null);
  let text = $state('');
  let dirty = $state(false);
  let message = $state('');

  $effect(() => {
    if (current === null && files.length) select(files[0]);
  });

  function select(f) {
    current = f.name;
    text = f.text;
    dirty = false;
  }

  async function save() {
    try {
      await api.save(current, text);
      dirty = false;
      message = `saved ${current}`;
      onsaved?.();
    } catch (e) {
      message = e.message;
    }
  }

  function keydown(e) {
    if ((e.ctrlKey || e.metaKey) && e.key === 's') {
      e.preventDefault();
      save();
    }
  }
</script>

<div class="wrap">
  <aside>
    {#each files as f}
      <button class:active={f.name === current} onclick={() => select(f)}>{f.name}</button>
    {/each}
    <h3>Problems</h3>
    {#if !project.diagnostics.length}<div class="ok small">none</div>{/if}
    {#each project.diagnostics as d}
      <div class="diag">
        <div><span class="bad mono">{d.code}</span> {d.message}</div>
        {#if d.path}<div class="muted mono small">{d.file ?? ''} {d.path}</div>{/if}
        {#if d.help}<div class="small">help: {d.help}</div>{/if}
      </div>
    {/each}
  </aside>
  <section>
    <div class="bar">
      <b class="mono">{current}</b>
      {#if dirty}<span class="warn small">unsaved</span>{/if}
      <span class="muted small">{message}</span>
      <button class="primary" onclick={save} disabled={!dirty}>Save (Ctrl+S)</button>
    </div>
    <textarea class="mono" bind:value={text} oninput={() => (dirty = true)} onkeydown={keydown} spellcheck="false"></textarea>
  </section>
</div>

<style>
  .wrap { display: grid; grid-template-columns: 300px 1fr; height: 100%; }
  aside { border-right: 1px solid var(--line); padding: 12px; display: flex; flex-direction: column; gap: 4px; overflow: auto; background: var(--panel); }
  aside > button { text-align: left; background: transparent; border-color: transparent; font-family: var(--mono); font-size: 12.5px; }
  aside > button.active { background: var(--panel-2); border-color: var(--line); }
  .diag { padding: 6px 0; border-bottom: 1px solid var(--line); font-size: 13px; }
  .small { font-size: 12px; }
  section { display: grid; grid-template-rows: auto 1fr; padding: 12px; gap: 8px; min-height: 0; }
  .bar { display: flex; gap: 12px; align-items: center; }
  .bar button { margin-left: auto; }
  textarea { width: 100%; height: 100%; resize: none; font-size: 13px; line-height: 1.5; tab-size: 2; }
</style>
