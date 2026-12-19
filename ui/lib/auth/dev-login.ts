export type DevLogin = { identifier: string; password: string };

/**
 * What the sign-in form starts with when `proton run` or Proton Studio serves
 * this console on a development database: the person asked for in `?as=`, and
 * the password everyone there has. A production build never fills the form in,
 * whatever its environment says.
 */
export function getDevLogin(as: string | string[] | undefined) {
  const password = process.env.ATOM_UI_DEV_PASSWORD;
  if (process.env.NODE_ENV !== "development" || !password) return undefined;
  if (typeof as !== "string" || !as) return undefined;
  return { identifier: as, password } satisfies DevLogin;
}
