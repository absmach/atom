<script>
  // The inputs and what they compile to, side by side: the Cedar sources on
  // the left, the data model they describe on the right. Saving updates the
  // diagram; clicking a model shows its declaration.
  import Source from './Source.svelte';
  import Model from './Model.svelte';

  let { project, onsaved } = $props();
  let reveal = $state(null);
  let n = 0;
</script>

<div class="design">
  <section class="src"><Source {project} {onsaved} {reveal} /></section>
  <section class="graph">
    <Model {project} onselect={(name) => (reveal = { name, n: ++n })} />
  </section>
</div>

<style>
  .design { display: grid; grid-template-columns: minmax(320px, 44%) minmax(0, 1fr); height: 100%; min-height: 0; }
  .src { min-height: 0; min-width: 0; border-right: 1px solid var(--line); background: var(--panel); }
  .graph { min-height: 0; min-width: 0; }
</style>
