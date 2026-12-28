// What is shown in each picture, and which parts are numbered. The numbers
// are those of the table under the picture in docs/content/docs/guide.

const person = (n) =>
  `00000000-0000-4000-8000-${n.toString(16).padStart(12, "0")}`;

const link = (at, name) => at.getByRole("link", { name });
/** By its whole name, or by a pattern. */
const button = (at, name) => at.getByRole("button", { name, exact: true });
const right = (of) => ({ of, side: "right" });
const top = (of) => ({ of, side: "top" });

async function open(page, path) {
  // Studio first goes back to the page it showed last.
  await link(page, /^Model\b/)
    .first()
    .waitFor();
  await page.evaluate((p) => {
    history.pushState(null, "", p);
    dispatchEvent(new PopStateEvent("popstate"));
  }, path);
  await page.waitForTimeout(1200);
}

/** Picks who asks, in the playground, the tests or "View as". */
async function as(page, at, name) {
  await at.getByLabel("Who", { exact: true }).click();
  await page.getByPlaceholder("Find by name").fill(name);
  await page.getByRole("option", { name }).first().click();
  await page.waitForTimeout(800);
}

/** Running the app, which also makes its database. */
export async function run({ page, shot }) {
  await open(page, "/app?view=run");
  // The top bar has buttons of the same names.
  const main = page.getByRole("main");
  await button(main, "Run the app").click();
  await link(main, "Open the app").waitFor({ timeout: 150_000 });
  await page.waitForTimeout(2500);
  await shot("run", [
    page.getByRole("heading", { name: "Running" }),
    button(page, "Reset and reseed"),
    right(button(main, "Stop")),
    right(link(main, "Open the app")),
    page.getByPlaceholder("Find", { exact: true }),
    right(page.getByRole("combobox").first()),
  ]);
  await button(page, /^Log/).click();
  await page.waitForTimeout(800);
  await shot("run-people", [
    page.getByText("Sign in as").first(),
    right(page.getByPlaceholder(/Find by name/)),
    link(main, /^App\b/).first(),
    right(link(main, /^Console/).first()),
  ]);
}

/** What only looks at the booking app, each in a page of its own. */
export const reading = {
  async model({ page, shot }) {
    const tab = (name) => link(page, new RegExp(`^${name}\\b`)).first();
    await open(page, "/");
    await tab("Model").waitFor();
    await page.waitForTimeout(2500);
    await shot("studio", [
      top(tab("Model")),
      top(page.getByText("Next", { exact: true })),
      top(link(page, "Show me")),
      top(button(page, "Advanced")),
      top(button(page, "Agents")),
      top(link(page, /Guide/)),
    ]);

    const find = page.getByPlaceholder("Find a model or field");
    await find.fill("Booking");
    await page.waitForTimeout(800);
    await button(page, "Booking").first().click();
    await page.waitForTimeout(1200);
    await shot("model-card", [
      top(find),
      top(button(page, "Code")),
      right(page.getByRole("heading", { name: "Booking", exact: true })),
    ]);
    await open(page, "/?view=cedar");
    await shot("model-cedar");
    await open(page, "/?view=sql");
    await shot("model-sql");
  },
  async data({ page, shot }) {
    await open(page, "/data?table=booking");
    await page.waitForTimeout(1500);
    await shot("data", [
      top(page.getByPlaceholder("Find a table")),
      top(page.getByRole("tab", { name: "Columns" })),
      top(button(page, "View as")),
      top(button(page, "Ask")),
      top(button(page, "Add rows")),
      top(button(page, "Insert row")),
      right(button(page, "SQL")),
      top(page.getByLabel("Find in booking")),
    ]);
    await page.locator("tbody tr").first().locator("td").first().click();
    await page.waitForTimeout(1000);
    const record = page.getByRole("complementary", { name: "Record" });
    await record.getByText("contact_name").hover();
    await shot("data-record", [
      record.getByRole("heading").first(),
      top(record.getByLabel("Access to the record")),
      top(record.getByLabel("Delete the record")),
      right(record.getByLabel("Change contact_name")),
    ]);
    await record.getByLabel("Close the record").click();
    await button(page, "View as").click();
    await page.waitForTimeout(500);
    await as(page, page, "Ben");
    await button(page, "View as Ben").click();
    await page.waitForTimeout(1500);
    await shot("data-view-as");
    for (const name of ["migrations", "seeds", "advice"]) {
      await open(page, `/data?view=${name}`);
      await page.waitForTimeout(1500);
      await shot(`data-${name}`);
    }
  },
  async access({ page, shot }) {
    const main = page.locator("main");
    await open(page, `/access?view=ask&model=Booking&id=${person(300)}`);
    await as(page, main, "Ana");
    await page.waitForTimeout(1500);
    await page.locator("main summary").first().click();
    await page.waitForTimeout(500);
    await shot("access-playground", [
      main.getByLabel("Who", { exact: true }),
      main.getByLabel("Working in"),
      main.getByLabel("Model", { exact: true }),
      main.getByLabel("Record", { exact: true }),
      page.locator("main summary").first(),
      page.locator("main details ul").first(),
      right(button(main, /Save as a test/)),
    ]);
    await open(page, "/access");
    await page.waitForTimeout(2500);
    await shot("access", [
      main.getByRole("heading", { name: "Booking", exact: true }),
      main.locator("summary").first(),
      right(main.locator("p").filter({ hasText: "Before a release" })),
      right(button(page, "Advanced")),
    ]);
    await open(page, "/access?view=roles");
    // Its first row: the heading stays in sight by itself.
    await main
      .getByText("Booking", { exact: true })
      .evaluate((e) =>
        e.closest("tr").nextElementSibling.scrollIntoView({ block: "center" }),
      );
    await shot("access-roles");
    await open(page, "/access?view=proofs");
    await page.waitForTimeout(2500);
    await button(main, /^Booking/)
      .or(main.getByText("Booking", { exact: true }))
      .first()
      .click();
    await page.waitForTimeout(500);
    await shot("access-proofs");
    await open(page, "/access?view=tests");
    await page.waitForTimeout(2000);
    await page.locator("main summary").first().click();
    await shot("access-tests");
    const grid = main.getByText("The test data").first();
    await grid.evaluate((e) => e.scrollIntoView());
    await page.waitForTimeout(500);
    await shot("access-test-data");
  },
  async guide({ page, shot }) {
    await open(page, "/guide?page=guide/studio");
    await page.getByLabel("Search the guide").fill("holders");
    await page.waitForTimeout(1200);
    await shot("guide", [
      page.getByLabel("Search the guide"),
      page.getByRole("navigation", { name: "Guide" }).locator("ul").first(),
      page.getByRole("navigation", { name: "On this page" }),
      right(link(page, /Guide/)),
    ]);
  },
};

/** What changes its files, or what every page shows. */
export const changing = {
  async problem({ page, shot, read, write }) {
    const schema = read("schema/app.cedarschema");
    await open(page, "/");
    // Hidden in one page, it is hidden in the next.
    const source = page.getByRole("complementary", { name: "Code" });
    await button(page, "Code").waitFor();
    if (!(await source.isVisible())) await button(page, "Code").click();
    write(
      "schema/app.cedarschema",
      schema.replace("customer: Human", "customer: Humn"),
    );
    await page.waitForTimeout(4000);
    await shot("model-problem");
    write("schema/app.cedarschema", schema);
    await page.waitForTimeout(3000);
  },
  async refuted({ page, shot, read, write }) {
    const policies = read("schema/access.cedar");
    write(
      "schema/access.cedar",
      `${policies}\npermit (principal, action == Action::"delete", resource is Booking);\n`,
    );
    await page.waitForTimeout(1500);
    await open(page, "/access?view=proofs");
    await page.waitForTimeout(6000);
    await shot("access-refuted");
    write("schema/access.cedar", policies);
    await page.waitForTimeout(3000);
  },
  async ui({ page, shot }) {
    await open(page, "/app");
    await page.getByText("signed in as").waitFor({ timeout: 60_000 });
    // The rules were changed back just now, and the app starts again.
    await page.getByText(/^The app runs/).waitFor({ timeout: 90_000 });
    await page.waitForTimeout(3000);
    await shot("ui-canvas", [
      top(page.getByLabel("Role")),
      top(button(page, "Find")),
      top(button(page, "Edit")),
      top(button(page, "Play")),
      top(button(page, "Move")),
      top(button(page, "Notes")),
      top(button(page, "Theme")),
      top(button(page, "Check")),
      top(button(page, "Fit")),
    ]);
    const element = page.getByRole("complementary", { name: "The element" });
    const heading = page
      .frameLocator("iframe")
      .first()
      .getByRole("heading", { name: "Find a business" });
    const box = await heading.boundingBox();
    if (box) await page.mouse.click(box.x + 20, box.y + box.height / 2);
    await page.waitForTimeout(1500);
    await shot("ui-edit", [element]);
    await page.keyboard.press("Escape");
    await button(page, "Theme").click();
    await page.waitForTimeout(800);
    await shot("ui-theme", [
      page.getByRole("complementary", { name: "Theme" }),
    ]);
    await button(page, "Check").click();
    await page.waitForTimeout(500);
    await button(page, "Check every screen").click();
    await page.waitForTimeout(1500);
    await page
      .getByText(/^Checking:/)
      .waitFor({ state: "detached", timeout: 90_000 });
    await page.waitForTimeout(800);
    await shot("ui-check", [
      button(page, "Check every screen"),
      page.getByRole("list", { name: "Screens" }),
    ]);
    await open(page, "/app?view=look");
    await page
      .getByText("Colors", { exact: true })
      .evaluate((e) => e.scrollIntoView());
    await shot("ui-look");
  },
  async agents({ page, shot }) {
    await open(page, "/");
    // Left open by the problem's picture.
    await button(page, "Code").click();
    await button(page, "Agents").click();
    const pane = page.getByRole("complementary", { name: "Agents" });
    const box = pane.getByLabel("Ask the agent");
    await box.fill("Write down how bookings work");
    await box.press("Enter");
    await pane.getByText("Done", { exact: true }).waitFor({ timeout: 90_000 });
    await shot("agents", [
      button(page, "Agents"),
      button(pane, "Undo"),
      box,
      top(pane.getByRole("combobox", { name: "Agent" })),
    ]);
    await button(pane, "Undo").click();
    await pane.getByText("Undone", { exact: true }).waitFor();
    await button(page, "Agents").click();
  },
};

/** An empty folder, from a sentence to a plan. */
export async function newApp({ page, shot }) {
  const about = page.getByRole("textbox", {
    name: "What do you want to build?",
  });
  await about.fill(
    "A library: members borrow books, librarians look after the shelves and chase what is late.",
  );
  await shot("new-describe", [
    about,
    button(page, "Add a spec or notes"),
    page.getByLabel("Agent"),
    right(button(page, "Continue")),
  ]);
  await button(page, "Continue").click();
  await button(page, "Only librarians").click();
  await button(page, "Two weeks").click();
  await shot("new-decide", [
    button(page, "Only librarians"),
    page.getByPlaceholder("Something else…").first(),
    right(button(page, "Draft the plan")),
  ]);
  await button(page, "Draft the plan").click();
  const keeps = page.getByLabel("What it keeps");
  await keeps.waitFor();
  await shot("new-agree", [
    keeps,
    page.getByLabel(/^Who may/).first(),
    button(page, "Build it"),
  ]);
}
