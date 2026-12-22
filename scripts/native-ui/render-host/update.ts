/** Updates a pattern on a disposable server while a page and a feed show it. */

import { expect } from "@std/expect";
import { webkit } from "../../../runtime/client/integration/browser.ts";
import { openRenderer } from "./session.ts";
import { installChannel } from "./test-channel.ts";

const [flag, directory, space, address] = Deno.args;
if (flag !== "--disposable" || !directory || !space || !address) {
  throw new Error("Expected --disposable DIR SPACE ADDRESS");
}
const { ffi, session, mount } = openRenderer(directory);

/** Saves the counter with a new title, which its `name` export repeats. */
async function update(title: string) {
  const source = await Deno.readTextFile(directory + "/counter/main.tsx");
  const entry = directory + "/updated/main.tsx";
  await Deno.mkdir(directory + "/updated", { recursive: true });
  await Deno.writeTextFile(
    entry,
    source.replace("Simple Counter", title).replace("`Counter:", "`" + title),
  );
  const { success } = await new Deno.Command("target/debug/cf", {
    args: ["save", space, entry, "--lock", directory + "/counter.lock"],
    clearEnv: true,
    env: JSON.parse(await Deno.readTextFile(directory + "/session.json")),
    stdout: "null",
  }).output();
  expect(success).toBe(true);
}

const request = new TextEncoder().encode(
  JSON.stringify({ op: "follow", address: address + "/name" }),
);
const feed = ffi.ui_request_open(session, request, BigInt(request.length));

/** Reads the feed until an observation contains `text`. */
async function feedShows(text: string) {
  while (true) {
    const packet = await ffi.ui_receive(feed);
    if (!packet) throw new Error("The feed ended before it showed " + text);
    const json = new Deno.UnsafePointerView(packet).getCString();
    ffi.ui_release(packet);
    if (json.includes(text)) return;
  }
}

try {
  // With no page open, the server ends only the feed. With one open, it ends
  // the session of both.
  await feedShows("Counter: 0");
  await update("Second");
  await feedShows("Second 0");
  await webkit(async (page) => {
    await installChannel(page);
    const view = await mount(page, address);
    // From here on the page and the host talk without the driver.
    const seen: string[] = [];
    let open = true;
    const failed = Promise.withResolvers<never>();
    const relay = async (step: () => Promise<void>) => {
      try {
        while (open) await step();
      } catch (error) {
        if (open) failed.reject(error);
      }
    };
    const relays = [
      relay(async () => {
        const packet = await view.next();
        seen.push(packet.kind);
        await page.evaluate(
          (s) => document.defaultView!.bridgeTest.send(s),
          JSON.stringify(packet),
        );
      }),
      relay(async () => {
        expect(view.send(await view.receive())).toBe(true);
      }),
    ];
    const pageShows = (selector: string, text: string) =>
      Promise.race([
        page.locator(selector, { hasText: text }).waitFor({ timeout: 25000 }),
        failed.promise,
      ]);
    const add = () => page.getByRole("button", { name: "+ Increment" }).click();
    try {
      await add();
      await pageShows("#counter-result", "1st");
      await feedShows("Second 1");
      await update("Third");
      await pageShows("h2", "Third");
      await feedShows("Third 1");
      await pageShows("#counter-result", "1st");
      await add();
      await pageShows("#counter-result", "2nd");
      await feedShows("Third 2");
      expect(seen).toContain("reset");
      expect(seen).not.toContain("close");
    } finally {
      open = false;
      ffi.ui_stop(view.host);
      await relays[0];
      view.close();
    }
  });
  console.log("An open web view and a data feed followed a pattern update");
} finally {
  ffi.ui_cancel(feed);
  ffi.ui_feed_close(feed);
  ffi.ui_session_close(session);
}
