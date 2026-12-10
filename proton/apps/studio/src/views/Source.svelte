<script>
  import { api } from '../lib/api.js';
  // `reveal`: { name, n } asks to show `entity <name>`; `n` changes on
  // every request, so asking twice for the same model works.
  let { project, onsaved, reveal = null } = $props();

  // The project's inputs, by what they are for. Several schema or policy
  // files are listed one by one.
  const kinds = [
    ['schema', 'Schema', (n) => n.endsWith('.cedarschema')],
    ['access', 'Access policies', (n) => n.endsWith('.cedar') && !n.endsWith('access.props.cedar')],
    ['props', 'Properties', (n) => n === 'access.props.cedar'],
    ['tests', 'Tests', (n) => n === 'access.tests.toml']
  ];
  const files = $derived.by(() => {
    const all = [
      ...project.sources.map((s) => ({ name: s.name, text: s.text })),
      { name: 'access.props.cedar', text: project.props ?? '' },
      { name: 'access.tests.toml', text: project.tests ?? '' }
    ];
    return kinds.flatMap(([, label, test]) => {
      const of = all.filter((f) => test(f.name));
      return of.map((f) => ({ ...f, label: of.length > 1 ? `${label} · ${f.name.split('/').pop()}` : label }));
    });
  });
  let current = $state(null);
  let text = $state('');
  let dirty = $state(false);
  let message = $state('');
  let area;

  $effect(() => {
    if (current === null && files.length) select(files[0]);
  });

  $effect(() => {
    if (reveal) show(reveal.name);
  });

  function select(f) {
    current = f.name;
    text = f.text;
    dirty = false;
    message = '';
  }

  /** Open the file that declares `entity <name>` and put the cursor there. */
  function show(name) {
    const re = new RegExp(`\\bentity\\s+${name}\\b`);
    const f = files.find((f) => f.name.endsWith('.cedarschema') && re.test(f.text));
    if (!f) {
      message = `${name} is built in or generated`;
      return;
    }
    if (f.name !== current) {
      if (dirty) {
        message = `${current} has unsaved changes`;
        return;
      }
      select(f);
    }
    requestAnimationFrame(() => {
      const at = text.search(re);
      if (at < 0 || !area) return;
      const line = text.slice(0, at).split('\n').length - 1;
      area.focus();
      area.setSelectionRange(at, at);
      area.scrollTop = Math.max(0, line * 19.5 - 40);
    });
  }

  async function save() {
    try {
      await api.save(current, text);
      dirty = false;
      message = `saved`;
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

<div class="source">
  <div class="bar">
    <select
      value={current}
      onchange={(e) => select(files.find((f) => f.name === e.currentTarget.value))}
      disabled={dirty}
      title={dirty ? 'Save first to switch files' : 'The file to edit'}
      aria-label="File"
    >
      {#each files as f}<option value={f.name}>{f.label}</option>{/each}
    </select>
    <span class="muted mono small">{current}</span>
    {#if dirty}<span class="warn small">unsaved</span>{/if}
    <span class="muted small">{message}</span>
    <button class="primary" onclick={save} disabled={!dirty}>Save (Ctrl+S)</button>
  </div>
  <textarea
    class="mono"
    bind:this={area}
    bind:value={text}
    oninput={() => (dirty = true)}
    onkeydown={keydown}
    spellcheck="false"
    wrap="off"
  ></textarea>
  <div class="problems">
    {#if !project.diagnostics.length}
      <span class="ok small">● no problems</span>
    {:else}
      {#each project.diagnostics as d}
        <div class="diag">
          <div><span class="bad mono">{d.code}</span> {d.message}</div>
          {#if d.path || d.file}<div class="muted mono small">{d.file ?? ''} {d.path ?? ''}</div>{/if}
          {#if d.help}<div class="small">help: {d.help}</div>{/if}
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .source { display: grid; grid-template-rows: auto 1fr auto; height: 100%; min-height: 0; padding: 10px 12px; gap: 8px; }
  select { background: var(--panel-2); border: 1px solid var(--line); border-radius: 6px; padding: 4px 8px; font-weight: 600; }
  .bar { display: flex; gap: 12px; align-items: center; }
  .bar button { margin-left: auto; }
  .small { font-size: 12px; }
  textarea { width: 100%; height: 100%; min-height: 0; resize: none; font-size: 13px; line-height: 1.5; tab-size: 2; }
  .problems { max-height: 28vh; overflow: auto; }
  .diag { padding: 6px 0; border-top: 1px solid var(--line); font-size: 13px; }
</style>
