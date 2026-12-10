// The window's layout, kept by the desktop app between launches: where the
// agent pane sits, its width and whether it is collapsed, and the order and
// width of the Source & model panels.

import { loadPrefs, savePrefs } from './agent.svelte.js';

export const prefs = $state({
  agent: { side: 'right', collapsed: false, width: 0 },
  design: { swapped: false, source: 0 }
});

loadPrefs().then((p) => {
  const a = p.agent ?? {};
  const d = p.design ?? {};
  prefs.agent.side = a.side === 'left' ? 'left' : 'right';
  prefs.agent.collapsed = !!a.collapsed;
  prefs.agent.width = Number(a.width) || 0;
  prefs.design.swapped = !!d.swapped;
  prefs.design.source = Number(d.source) || 0;
});

let timer;
/** Save the layout, once changes stop (dragging changes it continuously). */
export function persist() {
  clearTimeout(timer);
  timer = setTimeout(() => savePrefs($state.snapshot(prefs)), 300);
}

export const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
