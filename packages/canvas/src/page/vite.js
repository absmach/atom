/** Tells of each change that Vite put in the page, by its own client. */
export const vite = (changed) =>
  import(/* @vite-ignore */ `${location.origin}/@vite/client`)
    .then((client) => {
      client.createHotContext("/@atom-canvas").on("vite:afterUpdate", changed);
      return true;
    })
    .catch(() => false);
