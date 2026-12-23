import { expect, type Page, test } from "playwright/test";
import { openMailbox } from "./mailbox";
import { signIn } from "./sign-in";

const PORT = Number(process.env.ATOM_SMTP_PORT);
let mailbox: Awaited<ReturnType<typeof openMailbox>>;

// One mailbox, so one after the other.
test.describe.configure({ mode: "serial" });
test.beforeAll(async ({ browserName: _ }, { project }) => {
  test.skip(project.name !== "desktop", "one run has the mailbox");
  test.skip(!PORT, "set ATOM_SMTP_PORT to where Atom sends its emails");
  mailbox = await openMailbox(PORT);
});
test.afterAll(async () => {
  await mailbox?.close();
});

const address = (name: string) => `${name}-${Date.now()}@mail.test`;

async function enter(page: Page, email: string, password: string) {
  await page.getByLabel("Email or Username").fill(email);
  await page.getByRole("textbox", { name: "Password" }).fill(password);
  await page.getByRole("button", { name: "Sign In" }).click();
}

/** A new account, whose address is verified by the link it was sent. */
async function register(page: Page, email: string, password: string) {
  await page.getByLabel("Name", { exact: true }).fill(email.split("@")[0]);
  await page.getByLabel("Email", { exact: true }).fill(email);
  await page.getByLabel("Password", { exact: true }).fill(password);
  await page.getByLabel("Confirm password").fill(password);
  await page.getByRole("button", { name: "Create account" }).click();
  const link = await mailbox.link(email, "/auth/email/verify");
  expect((await page.request.get(link)).ok()).toBe(true);
  await page.getByRole("link", { name: "Back to sign in" }).click();
}

/** Asks Atom as the page would: it takes no writes from elsewhere. */
async function ask(page: Page, path: string, data: object) {
  const answer = await page.evaluate(
    async ([path, body]) => {
      const headers = { "content-type": "application/json" };
      const response = await fetch(path, { method: "POST", headers, body });
      return { ok: response.ok, text: await response.text() };
    },
    [path, JSON.stringify(data)],
  );
  expect(answer.ok, `${path}: ${answer.text}`).toBe(true);
  return answer.text ? JSON.parse(answer.text) : null;
}

test("a forgotten password is replaced through an email", async ({ page }) => {
  const email = address("ana");
  await page.goto("register");
  await register(page, email, "the first password");

  await page.getByRole("link", { name: "Forgot your password?" }).click();
  await page.getByLabel("Email", { exact: true }).fill(email);
  await page.getByRole("button", { name: "Send me a link" }).click();
  await expect(page.getByText("Check your email")).toBeVisible();

  await page.goto(await mailbox.link(email, "reset-password"));
  await page.getByLabel("New password").fill("the second password");
  await page.getByLabel("Confirm password").fill("the second password");
  await page.getByRole("button", { name: "Change password" }).click();
  await page.getByRole("link", { name: "Sign in" }).click();
  await enter(page, email, "the first password");
  await expect(page.getByText("Sign in failed")).toBeVisible();
  await enter(page, email, "the second password");
  await expect(page).toHaveURL(/\/dashboard$/);
});

test("a new email counts once its link is confirmed", async ({ page }) => {
  const [email, other] = [address("eva"), address("eva.new")];
  await page.goto("register");
  await register(page, email, "a password");
  await enter(page, email, "a password");
  await expect(page).toHaveURL(/\/dashboard$/);
  await ask(page, "/auth/email/change/request", {
    new_email: other,
  });

  await page.goto(await mailbox.link(other, "confirm-email-change"));
  await page.getByRole("button", { name: "Confirm email" }).click();
  await expect(page.getByText("Email changed")).toBeVisible();
  await page.context().clearCookies();
  await page.goto("login");
  await enter(page, other, "a password");
  await expect(page).toHaveURL(/\/dashboard$/);
});

test("someone invited registers, comes back and joins", async ({
  page,
  browser,
  baseURL,
}) => {
  const email = address("ben");
  await signIn(page);
  const name = `Invited ${Date.now()}`;
  const { id } = await ask(page, "/tenants", { name });
  await ask(page, `/tenants/${id}/invitations`, {
    invitee_email: email,
  });

  const context = await browser.newContext({ baseURL });
  const theirs = await context.newPage();
  await theirs.goto(await mailbox.link(email, "invitations/accept"));
  await theirs.getByRole("link", { name: "Create account" }).click();
  await register(theirs, email, "a password");
  await enter(theirs, email, "a password");
  await theirs.getByRole("button", { name: "Accept invitation" }).click();
  await expect(theirs.getByText("You have joined")).toBeVisible();
  const mine = await context.request.get("/invitations");
  const { items } = await mine.json();
  expect(items).toMatchObject([
    { tenant_id: id, accepted_at: expect.any(String) },
  ]);
  await context.close();
});
