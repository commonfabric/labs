const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, { owner, outsider, id, personal }) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = async (cookie) => {
      const context = await browser.newContext();
      const [name, value] = cookie.split("=");
      await context.addCookies([{ name, value, url: origin }]);
      return context.newPage();
    };

    const admitted = await page(owner);
    const refused = await page(outsider);
    const directory = new URL("/default/cabinet-directory", origin).href;
    const destination = new URL("/default/room-notebook/shared-" + id, origin)
      .href;
    for (
      const path of [directory, new URL("/#cabinet-directory", origin).href]
    ) {
      await admitted.goto(path);
      const room = admitted.getByRole("link", { name: "Shared collection" });
      await room.waitFor();
      await room.click();
      await admitted.getByText("Bound room data", { exact: true }).waitFor();
      if (path === directory) assert.equal(admitted.url(), destination);
      await admitted.reload();
      await admitted.getByText("Bound room data", { exact: true }).waitFor();
      await admitted.goBack();
      await admitted.getByRole("link", { name: "Shared collection" }).waitFor();
    }

    await admitted.goto(directory);
    await admitted.getByRole("link", { name: "Personal collection" }).click();
    await admitted.getByText("Private cabinet data", { exact: true }).waitFor();
    const privateDestination = new URL(
      "/default/room-notebook/" + personal.replace(":", "-"),
      origin,
    ).href;
    assert.equal(admitted.url(), privateDestination);
    await refused.goto(privateDestination);
    await refused.getByText("Unknown instance", { exact: true }).waitFor();
    assert.equal(
      await refused.getByText("Private cabinet data", { exact: true }).count(),
      0,
    );
    await refused.goto(directory);
    await refused.getByRole("heading", { name: "Cabinet directory" }).waitFor();
    assert.equal(
      await refused.getByRole("link", { name: "Shared collection" }).count(),
      0,
    );
    await refused.goto(destination);
    await refused.getByText("Unknown instance", { exact: true }).waitFor();
    assert.equal(
      await refused.getByText("Bound room data", { exact: true }).count(),
      0,
    );
  } finally {
    await browser.close();
  }
}

let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => input += chunk);
process.stdin.on("end", () => {
  check(process.argv[2], JSON.parse(input)).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
});
