<script>
  import { SvelteFlow, Background, Controls, MiniMap, MarkerType } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import ELK from 'elkjs/lib/elk.bundled.js';
  import ModelNode from '../lib/ModelNode.svelte';
  import { typeText } from '../lib/api.js';

  let { project } = $props();
  const elk = new ELK();
  const nodeTypes = { model: ModelNode };

  let nodes = $state.raw([]);
  let edges = $state.raw([]);
  let selected = $state(null);
  let showBuiltins = $state(true);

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
        colorMode="dark"
        nodesConnectable={false}
        onnodeclick={({ node }) => (selected = node.id)}
        onpaneclick={() => (selected = null)}
      >
        <Background />
        <Controls />
        <MiniMap />
      </SvelteFlow>
      <label class="toggle"><input type="checkbox" bind:checked={showBuiltins} /> built-in and generated models</label>
    </div>
    <aside>
      {#if sel}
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
        <h2>{Object.keys(schema.models).length} models</h2>
        <p class="muted">
          Tenant <code>{schema.tenant ?? 'none'}</code> · roles
          {#each schema.roles as r}<code class="role">{r}</code>{/each}
        </p>
        {#if Object.keys(schema.role_includes).length}
          <h3>Role inheritance</h3>
          {#each Object.entries(schema.role_includes) as [r, inc]}
            <div class="mono small">{r} → {inc.join(', ')}</div>
          {/each}
        {/if}
        <p class="muted small">Click a model to see its fields and access rules. Dashed edges are columns the compiler added to keep records inside their tenant.</p>
      {/if}
    </aside>
  </div>
{/if}

<style>
  .wrap { display: grid; grid-template-columns: 1fr 380px; height: 100%; }
  .canvas { position: relative; height: 100%; min-height: 400px; }
  aside { border-left: 1px solid var(--line); padding: 16px; overflow: auto; background: var(--panel); }
  .toggle { position: absolute; top: 10px; left: 10px; font-size: 12px; color: var(--muted); background: var(--panel); padding: 4px 8px; border-radius: 6px; border: 1px solid var(--line); }
  .small { font-size: 12px; }
  .role { margin-right: 4px; }
  .pad { margin: 20px; }
  :global(.svelte-flow) { --xy-background-color: var(--bg); }
</style>
