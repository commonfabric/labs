const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run(origin, baseline) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    for (const width of [390, 1280]) {
      const viewport = { width, height: 900 };
      const page = await browser.newPage({ viewport });
      const styles = [];
      page.on("request", (request) => {
        if (request.resourceType() === "stylesheet") {
          styles.push(new URL(request.url()).pathname);
        }
      });
      await page.goto(origin + "/#lunch_poll");
      await page.locator(".poll-compact .option").first().waitFor();
      assert.equal(
        await page.locator("body").getAttribute("data-presentation-style"),
        "lunch_poll",
      );
      const geometry = async (client) =>
        await client.evaluate(() => {
          const sizes = {};
          for (
            const selector of [
              ".sidebar",
              "main",
              ".page-header",
              ".poll-intro",
              ".option",
              ".votes",
              ".poll-visit-button",
            ]
          ) {
            const node = document.querySelector(selector);
            if (!node) continue;
            const rect = node.getBoundingClientRect();
            const style = getComputedStyle(node);
            sizes[selector] = [
              rect.x,
              rect.y,
              rect.width,
              rect.height,
              style.display,
              style.backgroundColor,
            ];
          }
          return sizes;
        });
      const candidate = await geometry(page);
      if (baseline) {
        const previous = await browser.newPage({ viewport });
        await previous.goto(baseline + "/#lunch_poll");
        await previous.locator(".poll-compact .option").first().waitFor();
        assert.deepEqual(candidate, await geometry(previous));
        await previous.close();
      }
      assert.equal(candidate[".poll-intro"][5], "rgb(255, 255, 255)");

      await page.evaluate(() => globalThis.location.hash = "home");
      await page.locator(".home-tabs").waitFor();
      assert.equal(
        await page.locator("body").getAttribute("data-presentation-style"),
        "home",
      );
      assert.equal(
        await page.locator(".home-tabs").evaluate((el) =>
          getComputedStyle(el).display
        ),
        "flex",
      );
      const probe = await page.evaluate(() => {
        const node = document.createElement("div");
        node.className = "poll-leader";
        document.querySelector("#content").append(node);
        const color = getComputedStyle(node).backgroundColor;
        node.remove();
        return color;
      });
      assert.equal(probe, "rgba(0, 0, 0, 0)");
      await page.evaluate(() => globalThis.location.hash = "topics");
      await page.getByRole("heading", { name: "Board" }).waitFor();
      assert.equal(
        await page.locator("body").getAttribute("data-presentation-style"),
        null,
      );
      assert.deepEqual(styles, ["/style.css"]);
      await page.close();
    }
  } finally {
    await browser.close();
  }
}

run(process.argv[2], process.argv[3]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
