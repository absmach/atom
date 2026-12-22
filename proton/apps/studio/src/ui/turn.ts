/** Changes that are written one after another, and what waits for them. */
export function inTurn() {
  // It never fails: what did is told by `kept`.
  let last: Promise<unknown> = Promise.resolve();
  const failed = new Map<string, Error>();
  return {
    /** Do `work` once those before it are done. It changes `what`: when that
     * failed before, and is kept now, it is as the person last wanted it. */
    add<T>(what: string[], work: () => Promise<T>): Promise<T> {
      const mine = last.then(work);
      last = mine.then(
        () => {
          for (const w of what) failed.delete(w);
        },
        (e: Error) => {
          for (const w of what) failed.set(w, e);
        },
      );
      return mine;
    },
    /** Once none is left to write. It fails when any of them was not kept,
     * once: whoever goes on after that has seen what there is. */
    async kept() {
      for (let all: unknown; all !== last; ) {
        all = last;
        await all;
      }
      if (!failed.size) return;
      const said = [...failed].map(([what, e]) => `${what} (${e.message})`);
      failed.clear();
      throw new Error(`Not kept: ${said.join(", ")}. Look again, then go on.`);
    },
  };
}

/** What an agent reads once it is asked for the UI: its look and its screens.
 * One for the page, so that a change is waited for on whichever tab it was
 * made. */
export const turn = inTurn();
