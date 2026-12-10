<script>
  import { Handle, Position } from '@xyflow/svelte';
  import { typeText } from './api.js';

  let { data } = $props();
  const m = $derived(data.model);
  const tone = $derived(
    m.scope.kind === 'tenant_root' ? 'root' : m.scope.kind === 'tenant' ? 'scoped' : 'global'
  );
  const rules = $derived(
    Object.keys(m.access.actions).length +
      Object.values(m.access.fields).reduce((n, f) => n + Object.keys(f).length, 0)
  );
</script>

<div class="node {tone}" class:builtin={m.origin === 'prelude' || m.origin === 'generated'}>
  <Handle type="target" position={Position.Left} />
  <div class="head">
    <span class="name">{m.name}</span>
    <span class="tags">
      {#if m.principal}<span title="principal">👤</span>{/if}
      {#if rules}<span class="rules" title="access rules">🔒{rules}</span>{/if}
      <span class="origin">{m.origin}</span>
    </span>
  </div>
  {#each Object.values(m.fields) as f}
    <div class="field" class:implicit={f.implicit}>
      <span>{f.name}</span><span class="ty">{typeText(f)}</span>
    </div>
  {/each}
  <Handle type="source" position={Position.Right} />
</div>

<style>
  .node {
    width: 250px; background: var(--panel); border: 1px solid var(--line);
    border-radius: 8px; font-size: 12px; overflow: hidden;
  }
  .node.root { border-color: var(--warn); }
  .node.scoped .head { border-left: 3px solid var(--accent); }
  .node.root .head { border-left: 3px solid var(--warn); }
  .node.builtin { opacity: .8; border-style: dashed; }
  .head {
    display: flex; justify-content: space-between; align-items: center;
    padding: 6px 10px; background: var(--panel-2); border-bottom: 1px solid var(--line);
  }
  .name { font-weight: 700; font-size: 13px; }
  .tags { display: flex; gap: 6px; align-items: center; color: var(--muted); font-size: 11px; }
  .field {
    display: flex; justify-content: space-between; gap: 8px; padding: 2px 10px;
    font-family: var(--mono); font-size: 11.5px; height: 21px; align-items: center;
  }
  .field .ty { color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 140px; }
  .field.implicit { opacity: .55; }
</style>
