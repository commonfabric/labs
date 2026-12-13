/** Drives compiled instances through Chrome's native and prefilled entry points. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page, WebSocket } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture, transfers } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { provision } from "../demo/serve.ts";
import { chrome, root, unitOnly, withShell } from "./browser.ts";
import { type Wire, withProxy } from "./wire.ts";

/** Builds a fresh root with its own database and the real native compiler. */
async function install(dir: string, name: string, entry: string) {
  return await build(
    fromFileUrl(
      new URL(`base/pattern-language/survey/${name}/${entry}.tsx`, root),
    ),
    join(dir, name),
    "127.0.0.1:0",
    fromFileUrl(new URL(`runtime/row-client/demo/${name}.json`, root)),
    false,
    undefined,
    "rust",
  );
}

/** Tracks every connection and reports faults even when the UI is optimistic. */
function observe(page: Page, errors: string[]) {
  page.setDefaultTimeout(15000);
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  const sockets: WebSocket[] = [];
  page.on("websocket", (socket) => {
    sockets.push(socket);
    socket.on("socketerror", (error) => errors.push(String(error)));
  });
  return sockets;
}

/** Requires confirmed writes over the original connection after session edits. */
async function discuss(page: Page, socket: WebSocket) {
  const fill = (label: string, value: string) =>
    page.locator(`cf-input[aria-label="${label}"] input`).fill(value);
  const click = (name: string) =>
    commitGesture(
      socket,
      () => page.getByRole("button", { name, exact: true }).click(),
    );
  await page.locator("summary").click();
  await fill("Display name", "Alex");
  await fill("Title", "Seed exchange");
  await fill("Body", "Which seeds should we bring?");
  await click("File Topic");
  await commitGesture(
    socket,
    () =>
      page.locator("aside li button").filter({ hasText: "#1 Seed exchange" })
        .click(),
  );
  const article = page.locator("article");
  await article.getByText("Alex", { exact: true }).waitFor();
  await article.getByText("Which seeds should we bring?").waitFor();
  await fill("Comment", "I can bring basil.");
  await click("Post Comment");
  await article.locator("ol").getByText("I can bring basil.").waitFor();
  expect(socket.isClosed()).toBe(false);
}

/** Keeps both pages live while checking committed state and warm navigations. */
async function exerciseRoutes(poll: Page, origin: string, wire: Wire) {
  const errors: string[] = [];
  const board = await poll.context().newPage();
  const votes = observe(poll, errors);
  const posts = observe(board, errors);
  let assets: string[] | undefined;
  const paths = new Set<string>();
  const visit = async (
    page: Page,
    slug: string,
    reload = false,
  ) => {
    const path = "/garden/" + slug;
    const url = origin + path + "?viewer=1";
    const socketReady = page.waitForEvent("websocket");
    if (reload) await page.reload();
    else {
      const link = page.getByRole("link", { name: slug, exact: true });
      expect(await link.getAttribute("href")).toBe(
        path + "?viewer=1",
      );
      await link.click();
    }
    const socket = await socketReady;
    await page.locator('body[data-ready="true"]').waitFor();
    expect(page.url()).toBe(url);
    expect(
      await page.getByLabel("Development identity").evaluate(
        (node) => (node as HTMLSelectElement).selectedIndex,
      ),
    ).toBe(1);
    expect(
      await page.locator('meta[name="viewport"]').getAttribute(
        "content",
      ),
    )
      .toBe("width=device-width,initial-scale=1");
    const live = new URL(socket.url());
    expect(live.host).toBe(new URL(origin).host);
    expect(live.pathname.startsWith(path + "/live/")).toBe(true);
    paths.add(live.pathname);
    const cookies = await page.context().cookies(
      origin + live.pathname,
    );
    expect(cookies.map((cookie) => cookie.path)).toEqual([
      live.pathname,
    ]);
    expect(cookies[0].httpOnly).toBe(true);
    const { resources } = await transfers(page);
    const urls = resources.map((entry) => entry.name).sort();
    const bytes = resources.map((entry) => entry.transferSize);
    console.log({ path, reload, assetBytes: bytes });
    if (!assets) {
      expect(new Set(urls).size).toBe(3);
      for (const url of urls) {
        expect(url.startsWith(origin + "/assets/")).toBe(true);
      }
      expect(urls.map((url) => url.split(".").pop()).sort())
        .toEqual(["js", "js", "wasm"]);
      for (const size of bytes) expect(size).toBeGreaterThan(0);
      assets = urls;
    } else {
      expect(urls).toEqual(assets);
      expect(bytes).toEqual([0, 0, 0]);
    }
    return socket;
  };
  await poll.goto(origin + "/");
  await poll.getByLabel("Development identity").selectOption("1");
  await poll.waitForURL(origin + "/?viewer=1");
  const vote = await visit(poll, "lunch");
  await board.goto(origin + "/?viewer=1");
  const post = await visit(board, "board");
  await commitGesture(vote, () => poll.getByText("Join poll").click());
  await discuss(board, post);
  const option = poll.locator("cf-input input");
  await option.fill("Noodles");
  await commitGesture(vote, () => option.press("Enter"));
  const green = () =>
    poll.getByRole("button", { name: "green", exact: true })
      .click();
  await commitGesture(vote, green);
  for (const socket of [vote, post]) {
    expect(socket.isClosed()).toBe(false);
    const { inbound } = wire(new URL(socket.url()).pathname);
    expect(inbound.toString()).toMatch(
      /^Sec-WebSocket-Extensions: permessage-deflate\b/im,
    );
  }
  const [nextVote, nextPost] = await Promise.all([
    visit(poll, "lunch", true),
    visit(board, "board", true),
  ]);
  await poll.getByText("Noodles: 1 green, 0 yellow, 0 red")
    .waitFor();
  await commitGesture(
    nextVote,
    () =>
      poll.getByRole("button", { name: "red", exact: true })
        .click(),
  );
  await poll.getByText("Noodles: 0 green, 0 yellow, 1 red")
    .waitFor();
  await commitGesture(
    nextPost,
    () =>
      board.locator("aside li button").filter({
        hasText: "#1 Seed exchange",
      }).click(),
  );
  await board.locator("article ol").getByText("I can bring basil.")
    .waitFor();
  expect(nextVote.isClosed() || nextPost.isClosed()).toBe(false);
  expect(paths.size).toBe(4);
  expect(votes).toHaveLength(2);
  expect(posts).toHaveLength(2);
  expect(errors).toEqual([]);
}

describe("compiled instances", { ignore: unitOnly }, () => {
  it("edits Rust Topics on the direct native connection", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await install(dir, "topics", "ui");
      const folder = join(dir, "topics");
      await using resources = new AsyncDisposableStack();
      const { child, ids, signers } = await provision(
        resources,
        [{ dir: folder }],
        folder,
        new URL("runtime/core/target/debug/commonfabric-row-server", root),
      );
      await chrome(async (page) => {
        const seed = (await Deno.readFile(join(folder, "viewer-0.seed")))
          .toHex();
        await page.addInitScript(({ origin, value }) => {
          if (location.origin === origin) {
            sessionStorage.setItem("row-fixture", value);
          }
        }, {
          origin: child.native,
          value: JSON.stringify({
            seed,
            identity: signers.identity,
            space: ids[0],
          }),
        });
        const errors: string[] = [];
        const sockets = observe(page, errors);
        await page.goto(child.native);
        await page.getByText("0 filed", { exact: true }).waitFor();
        expect(await page.locator("#boot").count()).toBe(0);
        await discuss(page, sockets[0]);
        expect(sockets).toHaveLength(1);
        expect(errors).toEqual([]);
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("shares cached assets across two live routes in one Chrome profile", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await install(dir, "lunch-poll", "main");
      await install(dir, "topics", "ui");
      const origin = "http://demo.localhost:8092";
      await withShell(
        [
          "runtime/row-client/scripts/space-demo.ts",
          "--space",
          "garden",
          "--port",
          "0",
          "--cache-assets",
          "--dev-origin",
          origin,
          "lunch=" + join(dir, "lunch-poll"),
          "board=" + join(dir, "topics"),
        ],
        (local) =>
          withProxy(
            local,
            true,
            (resolver, wire) =>
              chrome((page) => exerciseRoutes(page, origin, wire), [resolver]),
          ),
      );
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
