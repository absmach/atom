import { expect, test } from "playwright/test";
import { ask, signIn } from "./sign-in";

/** Atom's administrator, who is there from the start. */
const ADMIN = "00000000-0000-0000-0000-000000000001";

test("who is in a set is shown, added to and taken out", async ({ page }, {
  project,
}) => {
  test.skip(project.name !== "desktop", "the form is the same on a phone");
  await signIn(page);
  const { items: models } = await ask(page, "/app/models");
  test.skip(
    !models.some((m: { name: string }) => m.name === "Channel"),
    "Atom runs another app than examples/magistrala",
  );

  const at = Date.now();
  const { id: plant } = await ask(page, "/tenants", { name: `Plant ${at}` });
  const roles = { roles: ["admin"] };
  await ask(page, `/tenants/${plant}/members/${ADMIN}`, roles, "PUT");
  for (const name of ["press", "lathe"])
    await ask(page, "/entities", { kind: "device", name, tenant_id: plant });
  await ask(page, "/app/create", {
    tenant_id: plant,
    model: "Channel",
    values: { name: "telemetry" },
  });

  await page.goto("data?model=Channel");
  await page.getByRole("button", { name: "Every tenant" }).click();
  await page.getByRole("menuitem", { name: `Plant ${at}` }).click();
  await page.getByRole("button", { name: "Inspect" }).first().click();
  const publishers = page.getByRole("region", { name: "Publishers" });
  await expect(publishers.getByText("None yet.")).toBeVisible();
  for (const name of ["press", "lathe"]) {
    await publishers.getByLabel("Add to publishers").click();
    await page.getByRole("option", { name }).click();
    await publishers.getByRole("button", { name: "Add", exact: true }).click();
    await expect(
      publishers.getByRole("button", { name: `Take out ${name}` }),
    ).toBeVisible();
  }
  await publishers.getByRole("button", { name: "Take out press" }).click();
  await expect(publishers.getByText("press")).toBeHidden();
  await expect(publishers.getByText("lathe")).toBeVisible();
  // The other set has none of them.
  await expect(
    page.getByRole("region", { name: "Subscribers" }).getByText("None yet."),
  ).toBeVisible();
});
