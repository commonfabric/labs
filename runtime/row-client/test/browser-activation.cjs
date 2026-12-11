const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const origin = process.argv[2];
const notice = "Activate this control directly with your keyboard or pointer.";

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    const sent = [];
    page.on("request", (request) => {
      if (request.method() !== "POST") return;
      if (new URL(request.url()).pathname !== "/api/event") return;
      if (request.postDataJSON()?.action === "check") {
        sent.push(request.postDataJSON());
      }
    });
    const open = async (alias) => {
      await page.goto(origin + "#" + alias);
      await page.locator('#content[data-view-source="authoritative"]')
        .waitFor();
      return page.getByRole("listitem").filter({
        hasText: "Exercise both buttons",
      });
    };
    const guarded = await open("activation-checklist");
    const done = guarded.getByRole("button", { name: "Done" });
    await done.evaluate((element) => element.click());
    await page.locator("#notice").filter({ hasText: notice }).waitFor();
    assert.equal(sent.length, 0);
    await done.evaluate((element) =>
      element.dispatchEvent(new MouseEvent("click", { bubbles: true }))
    );
    assert.equal(sent.length, 0);
    const cdp = await page.context().newCDPSession(page);
    const { nodes } = await cdp.send("Accessibility.getFullAXTree");
    assert.ok(
      nodes.some(({ role, name, properties }) =>
        role?.value === "button" && name?.value === "Done" &&
        properties?.some((property) =>
          property.name === "focusable" && property.value.value === true
        )
      ),
    );
    await cdp.detach();
    await done.press("Enter");
    await guarded.getByText("Completed").waitFor();
    assert.equal(sent.length, 1);

    const reopen = guarded.getByRole("button", { name: "Reopen" });
    await reopen.evaluate((element) => element.click());
    await guarded.getByText("Open", { exact: true }).waitFor();
    assert.equal(sent.length, 2);
    const ordinary = await open("ordinary-checklist");
    await ordinary.getByRole("button", { name: "Done" }).evaluate((element) =>
      element.click()
    );
    await ordinary.getByText("Completed").waitFor();
    assert.equal(sent.length, 3);
    assert.equal(sent[2].workload, "ordinary-checklist");
    console.log(
      "Verified action metadata follows the button, independent of verb and workload names",
    );
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
