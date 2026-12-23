/** Tells of each change that Vite put in the page, by its own client. */
export const vite = (changed) => on("vite:afterUpdate", changed);

/** Tells that Vite cannot put a change in the page and loads it again, which
 * it does once what `asked` returns is done. */
export const reloads = (asked) => on("vite:beforeFullReload", asked);

/** Tells that React is about to draw what changed, in the same task. */
export const redraws = (asked) =>
  window.__registerBeforePerformReactRefresh?.(asked);

const on = (event, heard) =>
  import(/* @vite-ignore */ `${location.origin}/@vite/client`)
    .then((client) => {
      // Vite forgets what one of the same name listened to.
      client.createHotContext(`/@atom-canvas/${event}`).on(event, heard);
      return true;
    })
    .catch(() => false);
