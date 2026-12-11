const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(url) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage();
    const viewer = await browser.newPage();
    for (const page of [writer, viewer]) {
      await page.goto(url);
      await page.locator('#content[data-template="authored"]').waitFor();
    }
    const item = (page, label) =>
      page.getByRole("listitem").filter({
        has: page.getByRole("heading", { name: label, exact: true }),
      });
    const drill = item(writer, "Cordless drill");
    const saw = item(writer, "Hand saw");
    const otherDrill = item(viewer, "Cordless drill");
    const otherSaw = item(viewer, "Hand saw");
    const quantity = (tool, count) =>
      tool.getByText(`${count} available`, { exact: true }).waitFor();
    const event = async (button, verb, args) => {
      const [response] = await Promise.all([
        writer.waitForResponse((response) =>
          new URL(response.url()).pathname === "/api/event" &&
          response.request().postDataJSON()?.action === verb
        ),
        button.click(),
      ]);
      assert.deepEqual(response.request().postDataJSON().args, args);
      assert.equal(response.status(), 200);
      const reply = await response.json();
      assert.equal(reply.ok, true);
      return reply.revision;
    };

    await quantity(drill, 3);
    await quantity(saw, 2);
    const borrow = await event(
      drill.getByRole("button", { name: "Borrow" }),
      "move",
      {
        change: { kind: "borrow", tool: "drill", units: 1 },
      },
    );
    await quantity(drill, 2);
    await quantity(otherDrill, 2);
    const returned = await event(
      drill.getByRole("button", { name: "Return" }),
      "move",
      {
        change: { kind: "return", tool: "drill", units: 1 },
      },
    );
    assert.equal(returned, borrow + 1);
    await quantity(drill, 3);

    const received = await event(
      writer.getByRole("button", { name: "Receive one of each" }),
      "receive",
      {
        batch: {
          tools: [{ tool: "drill", units: 1 }, { tool: "saw", units: 1 }],
        },
      },
    );
    assert.equal(received, returned + 1);
    await quantity(drill, 4);
    await quantity(saw, 3);
    await quantity(otherDrill, 4);
    await quantity(otherSaw, 3);
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
