import { expect, test } from "playwright/test";
import { ask, signIn } from "./sign-in";

/** Atom's administrator, who is there from the start. */
const ADMIN = "00000000-0000-0000-0000-000000000001";
const PASSWORD = "Giving-Access-4821!";

test("access given on a record is had by the person it is for", async ({
  page,
  browser,
}, { project }) => {
  test.skip(project.name !== "desktop", "the form is the same on a phone");
  await signIn(page);
  const { items: models } = await ask(page, "/app/models");
  test.skip(
    !models.some((m: { name: string }) => m.name === "Booking"),
    "Atom runs another app than examples/proton-app",
  );

  const at = Date.now();
  const { id: market } = await ask(page, "/tenants", { name: `Market ${at}` });
  const join = (who: string, role: string) =>
    ask(page, `/tenants/${market}/members/${who}`, { roles: [role] }, "PUT");
  await join(ADMIN, "provider");
  const kim = `kim-${at}`;
  const { id: person } = await ask(page, "/entities", {
    kind: "human",
    name: kim,
  });
  await ask(
    page,
    `/entities/${person}/password`,
    { password: PASSWORD },
    "PUT",
  );
  await join(person, "member");

  const make = async (model: string, values: object) =>
    (await ask(page, "/app/create", { tenant_id: market, model, values })).id;
  const business = await make("Business", {
    owner: ADMIN,
    slug: `salon-${at}`,
    name: "The salon",
    category: "barber",
  });
  const service = await make("Service", {
    business,
    name: "A cut",
    category: "barber",
    price: 2000,
    duration: 1800,
  });
  const startsAt = Math.floor(at / 1000) + 86_400;
  await make("Booking", {
    business,
    service,
    customer: ADMIN,
    startsAt,
    endsAt: startsAt + 1800,
    contactName: "Gus the guest",
    contactEmail: "gus@mail.test",
    createdAt: Math.floor(at / 1000),
  });

  // Kim sees that the time is taken, and not by whom.
  const theirs = await (await browser.newContext()).newPage();
  await theirs.goto(new URL("login", page.url()).href);
  await ask(theirs, "/auth/login", { identifier: kim, secret: PASSWORD });
  const seen = async () => {
    const asked = { tenant_id: market, model: "Booking" };
    const { items } = await ask(theirs, "/app/list", asked);
    return items.map((b: { contactName: string | null }) => b.contactName);
  };
  expect(await seen()).toEqual([null]);

  await page.goto("data?model=Business");
  await page.getByRole("button", { name: "Every tenant" }).click();
  await page.getByRole("menuitem", { name: `Market ${at}` }).click();
  await page.getByRole("button", { name: "Inspect" }).first().click();
  const access = page.getByRole("region", { name: "Access" });
  await expect(access.getByRole("combobox", { name: "Grant" })).toHaveText(
    "Staff",
  );
  await access.getByLabel("To", { exact: true }).click();
  await page.getByPlaceholder("Find by name or id").fill(person);
  await page.getByRole("option", { name: person }).click();
  await access.getByRole("button", { name: "Give access" }).click();
  await expect(access.getByText(`Staff to ${kim}`)).toBeVisible();
  expect(await seen()).toEqual(["Gus the guest"]);

  await access.getByRole("button", { name: "Take back" }).click();
  await expect(access.getByText(`Staff to ${kim}`)).toBeHidden();
  expect(await seen()).toEqual([null]);
});
