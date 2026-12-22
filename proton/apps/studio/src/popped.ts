/** The path of a terminal in a window of its own. */
export const poppedPath = (id: number) => `/terminal/${id}`;

/** The terminal a window of its own shows, by its path; null for Studio. */
export function poppedTerminal(path: string): number | null {
  const m = /^\/terminal\/(\d+)$/.exec(path);
  return m ? Number(m[1]) : null;
}
