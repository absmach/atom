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
  await expect(page.getByText("Control plane overview")).toBeVisible();
}
