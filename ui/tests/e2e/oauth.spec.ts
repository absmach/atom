import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, type Page, test } from "playwright/test";
import { ask, fillIn, signIn } from "./sign-in";

/** The app: another site, whose one page is where it gets its people back. */
const app = createServer((_, answer) => {
  answer.setHeader("content-type", "text/html");
  answer.end("<p>Back in the app");
});
let BACK = "";
test.beforeAll(async () => {
  await new Promise<void>((ready) => app.listen(0, "127.0.0.1", ready));
  BACK = `http://127.0.0.1:${(app.address() as AddressInfo).port}/callback`;
});
test.afterAll(() => {
  app.close();
});

const verifier = randomBytes(32).toString("base64url");
const challenge = createHash("sha256").update(verifier).digest("base64url");

test.beforeEach(async ({ request }) => {
  const known = await request.get("/.well-known/openid-configuration");
  test.skip(!known.ok(), "set ATOM_OAUTH_PROVIDER_ENABLED=true");
});

function link(clientId: string, scope: string) {
  const query = new URLSearchParams({
    response_type: "code",
    client_id: clientId,
    redirect_uri: BACK,
    scope,
    state: "s 1",
    code_challenge: challenge,
    code_challenge_method: "S256",
  });
  return `/oauth/authorize?${query}`;
}

/** Trades the code in as an app in the browser does: from its own site. */
async function trade(page: Page, clientId: string, issuer: string) {
  const code = new URL(page.url()).searchParams.get("code") ?? "";
  return page.evaluate(
    async ([url, ...pairs]) => {
      const [client_id, code, code_verifier, redirect_uri] = pairs;
      const answer = await fetch(url, {
        method: "POST",
        body: new URLSearchParams({
          grant_type: "authorization_code",
          client_id,
          code,
          code_verifier,
          redirect_uri,
        }),
      });
      return answer.json();
    },
    [`${issuer}/oauth/token`, clientId, code, verifier, BACK] as const,
  );
}

test("an app is registered, let in and disconnected", async ({ page }) => {
  const name = `Planner ${Date.now()}`;
  await signIn(page);
  const issuer = new URL(page.url()).origin;

  await page.goto("operations/apps");
  await page.getByRole("button", { name: "Register an app" }).click();
  await page.getByLabel("Name").fill(name);
  await page.getByLabel("Redirect addresses").fill(BACK);
  await page.getByRole("checkbox").click();
  await page.getByRole("button", { name: "Register", exact: true }).click();
  await expect(page.getByText(`${name} is ready`)).toBeVisible();
  await page.getByRole("button", { name: "Done" }).click();
  const apps = await ask(page, "/oauth-clients");
  const items: { name: string; client_id: string }[] = apps.items;
  const clientId = items.find((item) => item.name === name)?.client_id ?? "";

  // Somebody who is not signed in yet signs in on the way.
  await page.context().clearCookies();
  await page.goto(link(clientId, "openid email read write"));
  await fillIn(page);
  await expect(page.getByText(`${name} wants to use`)).toBeVisible();
  await page.getByLabel(/change it where you may/).click();
  await page.getByRole("button", { name: "Allow" }).click();
  await expect(page.getByText("Back in the app")).toBeVisible();
  const back = new URL(page.url()).searchParams;
  expect([back.get("state"), back.get("iss")]).toEqual(["s 1", issuer]);
  const tokens = await trade(page, clientId, issuer);
  expect(tokens.scope.split(" ").sort()).toEqual(["email", "openid", "read"]);

  const works = async () => {
    const headers = { authorization: `Bearer ${tokens.access_token}` };
    return (await page.request.get("/oauth/userinfo", { headers })).status();
  };
  expect(await works()).toBe(200);
  await page.goto("profile");
  await page.getByRole("button", { name: `Disconnect ${name}` }).click();
  await page.getByRole("button", { name: "Disconnect", exact: true }).click();
  await expect(page.getByText(`${name} is disconnected`)).toBeVisible();
  expect(await works()).toBe(401);
});

test("someone else can sign in on the way, and say no", async ({ page }) => {
  await signIn(page);
  const made = await ask(page, "/oauth-clients", {
    name: `Other ${Date.now()}`,
    redirect_uris: [BACK],
  });
  await page.goto(link(made.client.client_id, "read"));
  await page.getByRole("link", { name: "Not you?" }).click();
  await fillIn(page);
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByText("Back in the app")).toBeVisible();
  expect(new URL(page.url()).searchParams.get("error")).toBe("access_denied");
});

test("an app has somebody sign in again first", async ({ page }) => {
  await signIn(page);
  const made = await ask(page, "/oauth-clients", {
    name: `Bank ${Date.now()}`,
    redirect_uris: [BACK],
  });
  // Atom counts in seconds: this sign-in is from before the app asked.
  await page.waitForTimeout(1_100);
  await page.goto(`${link(made.client.client_id, "read")}&prompt=login`);
  await fillIn(page);
  await page.getByRole("button", { name: "Allow" }).click();
  await expect(page.getByText("Back in the app")).toBeVisible();
  expect(new URL(page.url()).searchParams.get("code")).toBeTruthy();
});
