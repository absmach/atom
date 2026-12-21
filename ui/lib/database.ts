import { databaseOver } from "@atom/database/client";

/** Atom's database, as the signed-in caller. */
export const atomDatabase = databaseOver("atom", (path, init) =>
  fetch(`/api/database${path}`, { ...init, credentials: "same-origin" }),
);
