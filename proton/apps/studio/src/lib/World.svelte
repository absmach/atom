<script>
  import { val } from './api.js';
  let { world, before = null } = $props();

  function changed(model, id, field, v) {
    if (!before) return false;
    const b = before.records?.[model]?.[id]?.[field];
    return JSON.stringify(b) !== JSON.stringify(v);
  }
</script>

<div class="world">
  {#each Object.entries(world.records) as [model, recs]}
    {#each Object.entries(recs) as [id, rec]}
      <div class="rec">
        <span class="name">{model}#{id}</span>
        {#each Object.entries(rec) as [k, v]}
          <span class="kv" class:changed={changed(model, id, k, v)}>
            <span class="muted">{k}:</span> {val(v)}
          </span>
        {/each}
      </div>
    {/each}
  {/each}
</div>

<style>
  .world { font-family: var(--mono); font-size: 12px; display: grid; gap: 4px; }
  .rec { display: flex; flex-wrap: wrap; gap: 4px 12px; padding: 4px 8px; background: var(--bg); border-radius: 6px; }
  .name { font-weight: 700; }
  .changed { background: color-mix(in srgb, var(--warn) 25%, transparent); border-radius: 4px; padding: 0 4px; }
</style>
