const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, number) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage();
    const reader = await browser.newPage();
    const detail = `/default/top/${number}`;
    await writer.goto(origin + detail);
    await reader.goto(origin + detail + "?role=reader");
    const heading = `#${number} An updated activity label`;
    await writer.getByRole("heading", { name: heading }).waitFor();
    await reader.getByRole("heading", { name: heading }).waitFor();
    const post = writer.getByRole("button", { name: "Post comment" });
    assert.equal(
      await reader.getByRole("button", { name: "Post comment" }).count(),
      0,
    );
    await writer.getByRole("textbox", { name: "Comment" }).fill(
      "Authored clock advances from a browser comment",
    );
    await post.click();
    const comment = "Authored clock advances from a browser comment";
    await reader.getByText(comment, { exact: true }).waitFor();
    const record = writer.locator(".topic-comment").filter({
      hasText: comment,
    });
    await record.getByText("Manage comment", { exact: true }).click();
    await record.getByRole("button", { name: "Retract comment" }).click();
    await reader.getByText(comment, { exact: true }).waitFor({
      state: "detached",
    });
  } finally {
    await browser.close();
  }
}

check(process.argv[2], process.argv[3]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
