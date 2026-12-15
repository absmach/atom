<script>
  import { SvelteFlow, Background, Controls, MarkerType } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import ELK from 'elkjs/lib/elk.bundled.js';
  import ModelNode from '../lib/ModelNode.svelte';
  import { typeText } from '../lib/api.js';

  let { project, onselect } = $props();
  const elk = new ELK();
  const nodeTypes = { model: ModelNode };

  let nodes = $state.raw([]);
  let edges = $state.raw([]);
  let selected = $state(null);
  let showBuiltins = $state(true);
  let summary = $state(true);

  const schema = $derived(project.schema);

  function visible(m) {
    return showBuiltins || m.origin === 'project' || m.origin === 'extended';
  }

  async function layout(schema, showBuiltins) {
    if (!schema) return;
    const models = Object.values(schema.models).filter(visible);
    const names = new Set(models.map((m) => m.name));
    const width = 250;
    const graph = {
      id: 'root',
      layoutOptions: {
        'elk.algorithm': 'layered',
        'elk.direction': 'RIGHT',
        'elk.spacing.nodeNode': '40',
        'elk.layered.spacing.nodeNodeBetweenLayers': '90'
      },
      children: models.map((m) => ({
        id: m.name,
        width,
        height: 48 + Object.keys(m.fields).length * 21
      })),
      edges: []
    };
    const es = [];
    for (const m of models) {
      for (const f of Object.values(m.fields)) {
        const t = f.ty;
        const target = t.kind === 'ref' || t.kind === 'many' ? t.target : null;
        if (!target || !names.has(target) || target === m.name) continue;
        const id = `${m.name}.${f.name}`;
        graph.edges.push({ id, sources: [m.name], targets: [target] });
        es.push({
          id,
          source: m.name,
          target,
          label: t.kind === 'many' ? `${f.name}[]` : f.name,
          animated: t.kind === 'many',
          style: f.implicit ? 'stroke-dasharray: 4 4; opacity: .5' : '',
          markerEnd: { type: MarkerType.ArrowClosed },
          labelStyle: 'font-size: 11px'
        });
      }
    }
    const res = await elk.layout(graph);
    nodes = res.children.map((c) => ({
      id: c.id,
      type: 'model',
      position: { x: c.x, y: c.y },
      data: { model: schema.models[c.id], tenant: schema.tenant }
    }));
    edges = es;
  }

  $effect(() => {
    layout(schema, showBuiltins);
  });

  const sel = $derived(selected && schema?.models[selected]);
  const rules = $derived.by(() => {
    if (!sel) return [];
    const out = [];
    for (const [a, r] of Object.entries(sel.access.actions)) {
      if (r.allow_src) out.push([a, 'allow', r.allow_src]);
      if (r.deny_src) out.push([a, 'deny', r.deny_src]);
    }
    for (const [f, rs] of Object.entries(sel.access.fields)) {
      for (const [a, r] of Object.entries(rs)) {
        if (r.allow_src) out.push([`${a} .${f}`, 'allow', r.allow_src]);
      }
    }
    return out;
  });
</script>

{#if !schema}
  <div class="pad card bad">The schema does not compile. Open Source to see the problems.</div>
{:else}
  <div class="wrap">
    <div class="canvas">
      <SvelteFlow
        {nodes}
        {edges}
        {nodeTypes}
        fitView
        fitViewOptions={{ padding: 0.06, minZoom: 0.45, maxZoom: 1.2 }}
        minZoom={0.2}
        colorMode="dark"
        nodesConnectable={false}
        onnodeclick={({ node }) => {
          selected = node.id;
          onselect?.(node.id);
        }}
        onpaneclick={() => (selected = null)}
      >
        <Background />
        <Controls />
      </SvelteFlow>
      <label class="toggle"><input type="checkbox" bind:checked={showBuiltins} /> built-in and generated models</label>
    {#if !sel && !summary}
      <button class="show" onclick={() => (summary = true)} title="Show the summary">ⓘ</button>
    {/if}
    <aside class:open={sel} hidden={!sel && !summary}>
      {#if sel}
        <button class="x" onclick={() => (selected = null)} title="Close">✕</button>
        <h2>{sel.name} <span class="muted">· {sel.origin}</span></h2>
        <div class="muted small">
          table <code>{sel.table}</code> ·
          {#if sel.scope.kind === 'tenant'}inside tenant via <code>.{sel.scope.field}</code>
          {:else if sel.scope.kind === 'tenant_root'}the tenant
          {:else}global{/if}
          {#if sel.principal} · principal ({sel.principal}){/if}
        </div>
        <h3>Fields</h3>
        <table>
          <tbody>
            {#each Object.values(sel.fields) as f}
              <tr>
                <td class="mono">{f.name}{#if f.implicit}<span class="muted"> (added)</span>{/if}</td>
                <td class="mono muted">{typeText(f)}{f.unique ? ' unique' : ''}</td>
              </tr>
            {/each}
          </tbody>
        </table>
        <h3>Access</h3>
        {#if rules.length === 0}
          <div class="muted">No rules: every action is denied.</div>
        {:else}
          <table>
            <tbody>
              {#each rules as [what, kind, src]}
                <tr>
                  <td class="mono" style="white-space: nowrap">{what}</td>
                  <td class:bad={kind === 'deny'} class="small">{kind}</td>
                  <td class="mono">{src}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
        {#if Object.keys(sel.skip).length}
          <h3>Skipped properties</h3>
          {#each Object.entries(sel.skip) as [p, why]}<div class="small"><code>{p}</code>: {why}</div>{/each}
        {/if}
      {:else}
        <button class="x" onclick={() => (summary = false)} title="Hide">✕</button>
        <h3 class="first">{Object.keys(schema.models).length} models</h3>
        <p class="muted small">
          Tenant <code>{schema.tenant ?? 'none'}</code> · roles
          {#each schema.roles as r}<code class="role">{r}</code>{/each}
        </p>
        {#if Object.keys(schema.role_includes).length}
          <h3>Role inheritance</h3>
          {#each Object.entries(schema.role_includes) as [r, inc]}
            <div class="mono small">{r} → {inc.join(', ')}</div>
          {/each}
        {/if}
        <p class="muted small">Click a model for its fields and access rules. Dashed edges are tenant columns the compiler added.</p>
      {/if}
    </aside>
    </div>
  </div>
{/if}

<style>
  .wrap { height: 100%; }
  .canvas { position: relative; height: 100%; min-height: 400px; }
  /* A card over the diagram: a short summary, or the selected model. */
  aside {
    position: absolute; top: 10px; right: 10px; z-index: 5;
    width: 260px; max-height: calc(100% - 20px); overflow: auto;
    padding: 10px 14px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px;
    box-shadow: 0 6px 24px rgb(0 0 0 / .35);
  }
  aside.open { width: 380px; padding: 14px 16px; }
  aside h2 { margin-top: 0; padding-right: 24px; }
  .first { margin: 0 0 4px; }
  aside[hidden] { display: none; }
  .show { position: absolute; top: 10px; right: 10px; z-index: 5; padding: 2px 8px; }
  .x { position: absolute; top: 8px; right: 8px; background: transparent; border: 0; color: var(--muted); }
  .toggle { position: absolute; top: 10px; left: 10px; font-size: 12px; color: var(--muted); background: var(--panel); padding: 4px 8px; border-radius: 6px; border: 1px solid var(--line); }
  .small { font-size: 12px; }
  .role { margin-right: 4px; }
  .pad { margin: 20px; }
  :global(.svelte-flow) { --xy-background-color: var(--bg); }
</style>
