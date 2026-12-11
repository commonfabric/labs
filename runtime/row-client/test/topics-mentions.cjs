const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage();
    const peer = await browser.newPage();
    writer.setDefaultTimeout(8000);
    peer.setDefaultTimeout(8000);
    const target = origin + "/default/top/1";
    const targetRequests = [];
    peer.on("request", (request) => {
      targetRequests.push(new URL(request.url()));
    });
    const subscribed = peer.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/topic/subscribe")
    );
    await peer.goto(target);
    await peer.getByRole("region", { name: "Topic detail" }).waitFor();
    assert.equal((await subscribed).status(), 200);
    const closed = await browser.newPage();
    await closed.route(
      "**/api/topic/subscribe?**",
      (route) => route.fulfill({ status: 204 }),
    );
    await closed.goto(target);
    await closed.getByText(
      "Live topic updates stopped. Reopen this topic to reconnect.",
    ).waitFor();
    assert.equal(await closed.locator(".topic-detail h2").count(), 0);
    await closed.close();
    assert.equal(
      targetRequests.some(({ pathname }) => pathname.endsWith("/api/topic")),
      false,
    );

    await writer.goto(origin + "/default/topics");
    await writer.getByLabel("Title", { exact: true }).fill(
      "Browser prose source",
    );
    await writer.getByLabel("Description").fill(
      "Start with [archived context][#1]. #2 is plain text.",
    );
    await writer.getByRole("button", { name: "File topic" }).click();
    const newCard = writer.getByRole("link", { name: /Browser prose source/ });
    await newCard.waitFor();
    const source = new URL(await newCard.getAttribute("href"), writer.url());
    const backlink = peer.getByRole("link", { name: /Browser prose source/ });
    await backlink.waitFor();
    assert.equal(
      targetRequests.filter(({ pathname }) => pathname.endsWith("/api/topic"))
        .length,
      0,
    );
    assert.equal(
      new URL(await backlink.getAttribute("href"), peer.url()).href,
      source.href,
    );
    await newCard.click();
    await writer.waitForURL(source.href);
    const body = writer.locator(".topic-detail .message-text").first();
    const localLabel = body.getByRole("link", { name: "archived context" });
    await localLabel.waitFor();
    assert.equal(
      new URL(await localLabel.getAttribute("href"), writer.url()).href,
      target,
    );
    assert.equal(await body.getByRole("link").count(), 1);
    assert.match(await body.textContent(), /#2 is plain text/);
    let resume;
    const held = new Promise((resolve) => {
      resume = resolve;
    });
    await writer.route("**/api/topic?**", async (route) => {
      await held;
      await route.continue();
    }, { times: 1 });
    try {
      // The current discussion names this target outside the board's window.
      const targetHeading = await peer.locator(".topic-detail h2").innerText();
      await localLabel.click();
      await writer.getByRole("heading", { name: "#1 " + targetHeading })
        .waitFor();
      assert.equal(await writer.getByText("Loading topic…").count(), 0);
      assert.equal(
        await writer.getByRole("button", { name: "Post comment" }).count(),
        0,
      );
    } finally {
      resume();
    }
    await writer.waitForURL(target);
    await writer.getByRole("link", { name: /Browser prose source/ }).click();
    await writer.waitForURL(source.href);

    await writer.getByText("Edit body", { exact: true }).click();
    const editor = writer.getByRole("textbox", { name: "Topic body" });
    assert.equal(
      await editor.inputValue(),
      "Start with [archived context][#1]. #2 is plain text.",
    );
    await editor.fill("Replace it with [new target][#2].");
    await writer.getByRole("button", { name: "Save body" }).click();
    await backlink.waitFor({ state: "detached" });
    await body.getByRole("link", { name: "new target" }).waitFor();
    assert.equal(
      targetRequests.filter(({ pathname }) => pathname.endsWith("/api/topic"))
        .length,
      0,
    );
    await writer.reload();
    await body.getByRole("link", { name: "new target" }).waitFor();

    const session = await peer.evaluate(async () =>
      (await (await fetch("api/session")).json()).actor.id
    );
    console.log(JSON.stringify({ revoke: session }));
    const detail = peer.getByRole("region", { name: "Topic detail" });
    await detail.getByText("Topic unavailable", { exact: true }).waitFor();
    assert.equal(await detail.getByRole("heading").count(), 0);
    assert.equal(await detail.locator(".message-text").count(), 0);
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
