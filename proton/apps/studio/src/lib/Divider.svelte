<script>
  // A vertical divider between two panels: drag it to resize them, and the
  // small button at its bottom swaps them. `ondrag` gets the pointer's x.
  let { ondrag, ondone, onswap, title = 'Swap the panels' } = $props();
  let dragging = $state(false);

  function down(e) {
    if (e.button !== 0 || e.target.closest('button')) return;
    dragging = true;
    e.currentTarget.setPointerCapture(e.pointerId);
    e.preventDefault();
  }
  function move(e) {
    if (dragging) ondrag?.(e.clientX);
  }
  function up() {
    if (!dragging) return;
    dragging = false;
    ondone?.();
  }
</script>

<div
  class="divider"
  class:dragging
  role="separator"
  aria-orientation="vertical"
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
>
  {#if onswap}<button class="swap" onclick={onswap} {title}>⇄</button>{/if}
</div>

<style>
  .divider { position: relative; height: 100%; cursor: col-resize; touch-action: none; z-index: 6; }
  .divider::before { content: ''; position: absolute; top: 0; bottom: 0; left: 50%; width: 1px; background: var(--line); }
  .divider:hover::before, .dragging::before { width: 3px; margin-left: -1px; background: var(--accent); }
  .swap {
    position: absolute; bottom: 14px; left: 50%; transform: translateX(-50%);
    padding: 1px 6px; font-size: 13px; line-height: 18px; border-radius: 10px;
    background: var(--panel-2); border: 1px solid var(--line); color: var(--muted); cursor: pointer;
  }
  .swap:hover { color: var(--text); border-color: var(--accent); }
</style>
