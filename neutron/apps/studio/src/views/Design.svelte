<script>
  // The inputs and what they compile to, side by side: the Cedar sources and
  // the data model they describe. Saving updates the diagram; clicking a
  // model shows its declaration. Drag the divider to resize, or swap sides.
  import Source from './Source.svelte';
  import Model from './Model.svelte';
  import Divider from '../lib/Divider.svelte';
  import { prefs, persist, clamp } from '../lib/prefs.svelte.js';

  let { project, onsaved } = $props();
  let reveal = $state(null);
  let n = 0;
  let box;
  let boxWidth = $state(0);
  const d = prefs.design;
  const source = $derived(clamp(d.source || Math.round(boxWidth * 0.44), 260, Math.max(260, boxWidth - 280)));
  const cols = $derived(
    d.swapped ? `minmax(0, 1fr) 9px ${source}px` : `${source}px 9px minmax(0, 1fr)`
  );

  function drag(x) {
    const r = box.getBoundingClientRect();
    d.source = Math.round(d.swapped ? r.right - x : x - r.left);
  }
</script>

<div class="design" bind:this={box} bind:clientWidth={boxWidth} style:grid-template-columns={cols}>
  <section class="src" style:grid-column={d.swapped ? 3 : 1}>
    <Source {project} {onsaved} {reveal} />
  </section>
  <div class="div">
    <Divider
      ondrag={drag}
      ondone={() => {
        d.source = source;
        persist();
      }}
      onswap={() => {
        d.swapped = !d.swapped;
        persist();
      }}
      title="Swap source and model"
    />
  </div>
  <section class="graph" style:grid-column={d.swapped ? 1 : 3}>
    <Model {project} onselect={(name) => (reveal = { name, n: ++n })} />
  </section>
</div>

<style>
  .design { display: grid; grid-template-rows: minmax(0, 1fr); height: 100%; min-height: 0; }
  .src { grid-row: 1; min-height: 0; min-width: 0; background: var(--panel); }
  .graph { grid-row: 1; min-height: 0; min-width: 0; }
  .div { grid-row: 1; grid-column: 2; min-height: 0; }
</style>
