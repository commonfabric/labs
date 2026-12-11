const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function visit(browser, base, cookie, path) {
  const context = await browser.newContext({ acceptDownloads: true });
  const [name, value] = cookie.split("=");
  await context.addCookies([{ name, value, url: base }]);
  const page = await context.newPage();
  page.setDefaultTimeout(12_000);
  await page.goto(new URL(path, base).href);
  return page;
}

async function check(origin, { owner, peer, peerId, room }) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const bytes = Buffer.from("Specimen label\n", "utf8");
  try {
    const path = "/default/photo-notebook/shared-" + room;
    const writer = await visit(browser, origin, owner, path);
    const observer = await visit(browser, origin, peer, path);
    const hostRow = writer.getByRole("article").filter({
      hasText: "Sandstone",
    });
    const peerRow = observer.getByRole("article").filter({
      hasText: "Sandstone",
    });
    const writerInput = hostRow.getByLabel("Attach a file");
    await writerInput.waitFor();
    await peerRow.getByRole("heading", { name: "Sandstone" }).waitFor();
    assert.equal(await peerRow.getByLabel("Attach a file").count(), 0);
    await writerInput.setInputFiles({
      name: "field.txt",
      mimeType: "text/plain",
      buffer: bytes,
    });
    await hostRow.getByRole("button", { name: "Upload" }).click();
    await hostRow.getByText("File uploaded.").waitFor();
    await peerRow.getByRole("link", { name: "field.txt" }).waitFor();
    const png = Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC",
      "base64",
    );
    await writerInput.setInputFiles({
      name: "sample.png",
      mimeType: "image/png",
      buffer: png,
    });
    await hostRow.getByRole("button", { name: "Upload" }).click();
    const preview = peerRow.getByRole("img", { name: "Preview of sample.png" });
    await preview.waitFor();
    const previewUrl = await preview.evaluate((image) => image.src);
    const previewResponse = await observer.evaluate(async (href) => {
      const response = await fetch(href);
      return [
        response.status,
        response.headers.get("content-type"),
        Array.from(new Uint8Array(await response.arrayBuffer())),
      ];
    }, previewUrl);
    assert.deepEqual(previewResponse, [200, "image/png", Array.from(png)]);

    await observer.getByText("Photograph archive", { exact: true }).click();
    const directory = observer.locator("[data-row-file-directory]");
    const archiveFile = directory.getByRole("link", { name: "field.txt" });
    await archiveFile.waitFor();
    const url = new URL(await archiveFile.evaluate((link) => link.href));
    assert.equal(url.searchParams.get("workload"), "photo-notebook");
    assert.equal(url.searchParams.get("instance"), "shared:" + room);
    const captured = observer.waitForEvent("download");
    await archiveFile.click();
    const download = await captured;
    assert.equal(download.suggestedFilename(), "field.txt");
    const stream = await download.createReadStream();
    const chunks = [];
    for await (const chunk of stream) chunks.push(chunk);
    assert.deepEqual(Buffer.concat(chunks), bytes);

    const revoked = await writer.evaluate(async ({ room, peerId }) => {
      const result = await fetch("/api/chat-rooms", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: "revoke", room, member: peerId }),
      });
      return result.status;
    }, { room, peerId });
    assert.equal(revoked, 200);
    await observer.getByText("Unknown instance", { exact: true }).waitFor();
    assert.equal(
      await observer.getByRole("link", { name: "field.txt" }).count(),
      0,
    );
    assert.equal(
      await observer.evaluate(
        async (href) => (await fetch(href)).status,
        url.href,
      ),
      404,
    );

    assert.equal(
      await observer.evaluate(
        async (href) => (await fetch(href)).status,
        previewUrl,
      ),
      404,
    );

    await writer.reload();
    await writer.getByRole("link", { name: "field.txt" }).waitFor();
    assert.deepEqual(
      await writer.evaluate(async (href) =>
        Array.from(
          new Uint8Array(await (await fetch(href)).arrayBuffer()),
        ), url.href),
      Array.from(bytes),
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
