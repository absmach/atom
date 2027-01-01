import { expect, test } from "playwright/test";
import { signIn } from "./sign-in";

const PAGES = [
  ["home", "Home"],
  ["tenants", "Tenants"],
  ["data", "Data"],
  ["entities", "People"],
  ["audit", "Audit Logs"],
  ["operations/health", "System Health"],
  ["operations/jobs", "Jobs"],
  ["operations/signing-keys", "Signing Keys"],
  ["operations/apps", "Sign-in apps"],
  ["pki/authorities", "PKI Authorities"],
  ["pki/certificates", "PKI Certificates"],
  ["pki/actions", "PKI Actions"],
  ["playground", "Playground"],
  ["profile", "Profile"],
];

test("every page opens at its address, within its policy", async ({ page }) => {
  const broken: string[] = [];
  page.on("pageerror", (error) => broken.push(error.message));
  page.on("console", (message) => {
    if (/Content Security Policy/.test(message.text()))
      broken.push(message.text());
  });
  await signIn(page);
  for (const [path, title] of PAGES) {
    await page.goto(path);
    await expect(
      page.getByRole("heading", { name: title, exact: true }).first(),
    ).toBeVisible();
  }
  expect(broken).toEqual([]);
});

test("an address that is no page says so", async ({ page }) => {
  await signIn(page);
  await page.goto("nothing/here");
  await expect(page.getByText("No such page")).toBeVisible();
});
