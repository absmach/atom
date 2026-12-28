import { expect, type Page } from "playwright/test";

const IDENTIFIER = process.env.ATOM_ADMIN_IDENTIFIER ?? "admin";
const SECRET = process.env.ATOM_ADMIN_SECRET ?? "atom-development";

export async function fillIn(page: Page, identifier = IDENTIFIER) {
  await page.getByLabel("Email or Username").fill(identifier);
  await page.getByRole("textbox", { name: "Password" }).fill(SECRET);
  await page.getByRole("button", { name: "Sign In" }).click();
}

export async function signIn(page: Page) {
  await page.goto("login");
  await fillIn(page);
  await expect(
    page.getByRole("heading", { name: "Home", exact: true }),
  ).toBeVisible();
}

/** Asks Atom as the page would: it takes no writes from elsewhere. */
export async function ask(
  page: Page,
  path: string,
  data?: object,
  method = data ? "POST" : "GET",
) {
  const answer = await page.evaluate(
    async ([path, method, body]) => {
      const headers = { "content-type": "application/json" };
      const response = await fetch(path, { method, headers, body });
      return { ok: response.ok, text: await response.text() };
    },
    [path, method, data && JSON.stringify(data)] as const,
  );
  expect(answer.ok, `${path}: ${answer.text}`).toBe(true);
  return answer.text ? JSON.parse(answer.text) : null;
}
