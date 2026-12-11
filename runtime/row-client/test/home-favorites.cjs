const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const house = await browser.newContext();
    const owner = await house.newPage();
    const sameActor = await house.newPage();
    const stranger = await browser.newPage();
    for (const page of [owner, sameActor, stranger]) {
      page.setDefaultTimeout(8000);
    }
    const route = new URL("/#home", origin).href;
    await owner.goto(route);
    const spaces = owner.getByRole("region", { name: "Spaces" });
    for (let count = 1; count <= 2; count++) {
      await spaces.getByRole("textbox", { name: "Private room name" }).fill(
        "Design",
      );
      await spaces.getByRole("button", { name: "Create private room" }).click();
      await spaces.getByRole("heading", { name: "Design", exact: true }).nth(
        count - 1,
      ).waitFor();
    }
    const rooms = spaces.locator(".room").filter({
      has: owner.getByRole("heading", { name: "Design", exact: true }),
    });
    assert.equal(await rooms.count(), 2);
    const first = rooms.first();
    const destination = new URL(
      await first.getByRole("link", { name: "Open room" }).getAttribute("href"),
      owner.url(),
    ).hash;
    await first.getByRole("button", { name: "Add Design to favorites" })
      .click();
    await spaces.getByRole("button", { name: "Add General to favorites" })
      .click();

    const favorites = (page) => page.getByRole("region", { name: "Favorites" });
    const deepLink = new URL("/#home?tab=favorites", origin).href;
    await sameActor.goto(deepLink);
    const list = favorites(sameActor);
    await list.getByRole("heading", { name: "Design", exact: true }).waitFor();
    await list.getByRole("heading", { name: "General", exact: true }).waitFor();
    assert.equal(
      await sameActor.getByRole("link", { name: "Favorites" }).getAttribute(
        "aria-current",
      ),
      "page",
    );
    assert.equal(
      await list.getByRole("heading", { name: "Design" }).count(),
      1,
    );
    await stranger.goto(deepLink);
    await favorites(stranger).getByText("No favorites yet.").waitFor();

    await first.getByRole("textbox", { name: "New room name" }).fill(
      "Workshop",
    );
    await first.getByRole("button", { name: "Rename private room" }).click();
    const saved = list.locator(".room").filter({
      has: sameActor.getByRole("heading", { name: "Workshop", exact: true }),
    });
    await saved.waitFor();
    const open = saved.getByRole("link", { name: "Open room" });
    assert.equal(
      new URL(await open.getAttribute("href"), sameActor.url()).hash,
      destination,
    );
    await open.click();
    await sameActor.getByRole("heading", { name: "Workshop", exact: true })
      .waitFor();
    await sameActor.goto(deepLink);
    await saved.getByRole("button", {
      name: "Remove Workshop from favorites",
    }).click();
    await saved.waitFor({ state: "detached" });
    await sameActor.reload();
    await list.getByRole("heading", { name: "General", exact: true }).waitFor();
    assert.equal(await saved.count(), 0);
    await favorites(stranger).getByText("No favorites yet.").waitFor();
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
