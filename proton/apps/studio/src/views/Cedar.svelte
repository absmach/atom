<script>
  let { project } = $props();
  const cedar = $derived(project.schema?.cedar);
</script>

<div class="wrap">
  {#if !cedar}
    <p class="muted">The schema does not compile; fix the problems first.</p>
  {:else}
    <section>
      <h2>Policies <span class="muted">· generated from the access rules, validated by Cedar</span></h2>
      <pre class="card code">{cedar.policies}</pre>
    </section>
    <section>
      <h2>Cedar schema <span class="muted">· generated from the models</span></h2>
      <pre class="card code">{cedar.schema}</pre>
    </section>
  {/if}
</div>

<style>
  .wrap { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; padding: 16px; align-items: start; }
  .code { white-space: pre-wrap; font-size: 12px; margin: 0; }
</style>
