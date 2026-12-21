import { databaseOver } from "@atom/database/client";
import { atomFetch } from "@/lib/auth/session";

/** Atom's database, as the signed-in caller. */
export const atomDatabase = databaseOver("atom", (path, init) =>
  atomFetch(`/database${path}`, init),
);
