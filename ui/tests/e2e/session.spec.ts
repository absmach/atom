import { expect, test } from "playwright/test";
import { fillIn, signIn } from "./sign-in";

test("a deep link asks to sign in, and leads on from there", async ({
  page,
}) => {
  await page.goto("audit?audit.limit=50");
  await expect(page).toHaveURL(/\/login\?next=%2Faudit/);

  // Not the administrator: Atom locks a name after a few failures.
  await fillIn(page, `nobody-${Date.now()}`);
  await expect(page.getByText("Sign in failed")).toBeVisible();

  await fillIn(page);
  await expect(page).toHaveURL(/\/audit\?audit\.limit=50$/);
});

test("scripts cannot read the session", async ({ page }) => {
  await signIn(page);
  expect(await page.evaluate(() => document.cookie)).not.toContain(
    "atom_token",
  );
});

test("a token that ran out is renewed, a session that ended is not", async ({
  page,
  context,
}) => {
  await signIn(page);
  const cookies = await context.cookies();
  test.skip(
    !cookies.some((cookie) => cookie.name === "atom_refresh"),
    "this Atom gives no refresh tokens",
  );

  await context.clearCookies({ name: "atom_token" });
  await page.goto("tenants");
  await expect(page.getByRole("heading", { name: "Tenants" })).toBeVisible();
  await expect(page).toHaveURL(/\/tenants$/);

  await context.clearCookies();
  await page.goto("tenants");
  await expect(page).toHaveURL(/\/login\?next=%2Ftenants$/);
});

test("signing out ends the session", async ({ page }) => {
  await signIn(page);
  const sidebar = page.getByRole("button", { name: "Toggle Sidebar" }).first();
  const user = page.getByRole("button", { name: /human/i });
  if (!(await user.isVisible())) await sidebar.click();
  await user.click();
  await page.getByRole("menuitem", { name: "Log out" }).click();
  await expect(page.getByText("Sign in to Atom")).toBeVisible();
  await page.goto("dashboard");
  await expect(page).toHaveURL(/\/login$/);
});

test("another site's page cannot write with the session", async ({
  page,
  request,
  baseURL,
}) => {
  await signIn(page);
  const cookies = await page.context().cookies();
  const answer = await request.post(new URL("/app/list", baseURL).href, {
    headers: {
      cookie: cookies.map(({ name, value }) => `${name}=${value}`).join("; "),
      origin: "https://evil.test",
      "sec-fetch-site": "cross-site",
    },
    data: { model: "Any" },
  });
  expect(answer.status()).toBe(403);
});
