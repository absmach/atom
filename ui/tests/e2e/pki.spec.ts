import { expect, test } from "playwright/test";
import { signIn } from "./sign-in";

test("the certificate actions have a tab each", async ({ page }) => {
  await signIn(page);
  await page.goto("pki/actions");
  for (const name of [
    "Provision Tenant CA",
    "Issue from CSR",
    "Generate & Issue",
    "Bulk Revoke",
    "Retire Authority",
  ])
    await expect(page.getByRole("tab", { name })).toBeVisible();
  await page.getByRole("tab", { name: "Revoke", exact: true }).click();
  await expect(page.getByLabel("Reason (RFC 5280)")).toBeVisible();
});

test("the playground finds the operations of the schema", async ({ page }) => {
  await signIn(page);
  await page.goto("playground");
  const operations = page.getByPlaceholder(/Search \d+ operations/);
  const closed = page.getByText("ATOM_GRAPHQL_INTROSPECTION_ENABLED").first();
  await expect(operations.or(closed)).toBeVisible();
  test.skip(await closed.isVisible(), "this Atom does not show its schema");
  await operations.fill("revokeCertificate");
  await expect(page.getByText("revokeCertificateV2").first()).toBeVisible();
});
