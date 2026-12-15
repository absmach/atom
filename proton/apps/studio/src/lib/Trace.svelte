<script>
  import Trace from './Trace.svelte';
  let { trace, depth = 0 } = $props();
  // svelte-ignore state_referenced_locally
  let open = $state(depth < 3 || !trace.value);
</script>

<div class="t" style="padding-left: {depth ? 14 : 0}px">
  <button class="row" onclick={() => (open = !open)} disabled={!trace.children?.length}>
    <span class={trace.value ? 'ok' : 'bad'}>{trace.value ? '✓' : '✗'}</span>
    <span class="mono">{trace.label}</span>
    {#if trace.children?.length}<span class="muted">{open ? '▾' : '▸'}</span>{/if}
  </button>
  {#if open && trace.children}
    {#each trace.children as c}
      <Trace trace={c} depth={depth + 1} />
    {/each}
  {/if}
</div>

<style>
  .row {
    display: flex; gap: 8px; align-items: baseline; background: none; border: none;
    padding: 1px 0; text-align: left; width: 100%;
  }
  .row:disabled { cursor: default; color: inherit; }
</style>
