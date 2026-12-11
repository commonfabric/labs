const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function context(browser, origin, cookie) {
  const session = await browser.newContext();
  const separator = cookie.indexOf("=");
  await session.addCookies([{
    url: origin,
    name: cookie.slice(0, separator),
    value: cookie.slice(separator + 1),
  }]);
  return session;
}

async function run(origin, { room, memberId, ownerCookie, memberCookie }) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await (await context(browser, origin, ownerCookie)).newPage();
    const member = await context(browser, origin, memberCookie);
    const home = await member.newPage();
    const chat = await member.newPage();
    const saved = await member.newPage();
    for (const page of [owner, home, chat, saved]) page.setDefaultTimeout(8000);

    await owner.goto(new URL("/#fabrichat", origin).href);
    const panel = owner.locator("#shared-chat");
    await panel.locator("summary").click();
    const managed = panel.locator("section").filter({
      has: owner.getByRole("link", { name: "Workshop", exact: true }),
    });
    await managed.getByLabel("Member address", { exact: true }).waitFor();
    await home.goto(new URL("/default/home", origin).href);
    const spaces = home.getByRole("region", { name: "Spaces" });
    await spaces.getByRole("heading", { name: "My Spaces" }).waitFor();
    const card = spaces.locator(".room").filter({
      has: home.getByRole("heading", { name: "Workshop", exact: true }),
    });
    assert.equal(await card.count(), 0);
    const privateRoom = spaces.locator(".room").filter({
      has: home.getByRole("button", { name: "Rename private room" }),
    });

    const grant = async () => {
      await managed.getByLabel("Member address", { exact: true }).fill(
        memberId,
      );
      await managed.getByRole("button", { name: "Add member" }).click();
      await card.waitFor();
    };
    await grant();
    await card.getByRole("button", { name: "Select", exact: true }).click();
    await card.getByRole("button", { name: "Selected", exact: true }).waitFor();
    assert.equal(await card.getByText("Shared room").count(), 1);
    await saved.goto(new URL("/default/home", origin).href);
    await saved.getByRole("link", { name: "Favorites", exact: true }).click();
    const favorite = saved.getByRole("region", { name: "Favorites" })
      .locator(".room").filter({
        has: saved.getByRole("heading", { name: "Workshop", exact: true }),
      });
    assert.equal(await favorite.count(), 0);
    const addFavorite = card.getByRole("button", {
      name: "Add Workshop to favorites",
    });
    await addFavorite.click();
    const roomLink = favorite.getByRole("link", { name: "Open room" });
    await roomLink.waitFor();
    const href = await roomLink.getAttribute("href");
    assert.equal(href, "/default/fabrichat/shared-" + room);
    await roomLink.click();
    await saved.getByRole("heading", { name: "Workshop", exact: true })
      .waitFor();
    assert.equal(new URL(saved.url()).pathname, href);
    await saved.goBack();
    await favorite.waitFor();
    await chat.goto(new URL(href, origin).href);
    await chat.getByRole("heading", { name: "Workshop", exact: true })
      .waitFor();

    await managed.getByRole("button", { name: "Remove member" }).click();
    await card.waitFor({ state: "detached" });
    await favorite.waitFor({ state: "detached" });
    await chat.locator("#notice").getByText("Unknown instance", { exact: true })
      .waitFor();
    await privateRoom.getByRole("heading", { name: "Library", exact: true })
      .waitFor();

    await grant();
    await card.getByRole("button", { name: "Select", exact: true }).waitFor();
    await addFavorite.waitFor();
    assert.equal(await favorite.count(), 0);
    await addFavorite.click();
    await favorite.waitFor();
    await chat.reload();
    await chat.getByRole("heading", { name: "Workshop", exact: true })
      .waitFor();
    const peerPanel = chat.locator("#shared-chat");
    if (!await peerPanel.evaluate((panel) => panel.open)) {
      await peerPanel.locator("summary").click();
    }
    const joined = peerPanel.locator("section").filter({
      has: chat.getByRole("link", { name: "Workshop", exact: true }),
    });
    await joined.getByRole("button", { name: "Leave room", exact: true })
      .click();
    await card.waitFor({ state: "detached" });
    await favorite.waitFor({ state: "detached" });
    await chat.locator("#notice").getByText("Unknown instance", { exact: true })
      .waitFor();
    await home.reload();
    await privateRoom.getByRole("heading", { name: "Library", exact: true })
      .waitFor();
    assert.equal(await card.count(), 0);
  } finally {
    await browser.close();
  }
}

let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => input += chunk);
process.stdin.on("end", () => {
  run(process.argv[2], JSON.parse(input)).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
});
