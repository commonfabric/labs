/** Opens two signed Chrome windows on a disposable, loopback-only FabriChat room. */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join } from "@std/path";

import { bindFixture, chrome, root } from "../integration/browser.ts";
import { roomRows } from "./bench-chat.ts";
import { compile, install, tools } from "../bench/bench-install.ts";

const args = parseArgs(Deno.args, {
  boolean: ["verify"],
  string: ["port"],
  default: { port: "0" },
});
const port = Number(args.port);
if (!Number.isInteger(port) || port < 0 || port > 65535 || args._.length) {
  throw new Error("Usage: demo-server.ts [--port PORT] [--verify]");
}

const workspace = fromFileUrl(root);
const system = join(workspace, "patterns/system");
const bin = Deno.env.get("CF_RELEASE_DIR") ??
  join(workspace, "runtime/core/target/debug");
const temp = await Deno.makeTempDir();
try {
  const build = await tools(temp, bin);
  const room = await compile(
    join(temp, "room"),
    bin,
    join(system, "fabrichat/main.tsx"),
    system,
  );
  const home = await compile(
    join(temp, "home"),
    bin,
    join(system, "home/main.tsx"),
  );
  const profile = await compile(
    join(temp, "profile"),
    bin,
    join(system, "profile/main.tsx"),
  );
  const demo = await install(
    join(temp, "demo"),
    join(bin, "commonfabric-row-server"),
    port,
    build,
    room,
    roomRows(true),
    2,
    home,
    profile,
  );
  await demo.seed((url) =>
    chrome(
      async (owner) => {
        const pages = [owner, await owner.context().browser()!.newPage()];
        await Promise.all(pages.map(async (page, viewer) => {
          await bindFixture(page, url, demo.credentials(viewer));
          await page.goto(url + "/?viewer=" + viewer);
          await page.locator("nav").getByText("Member " + (viewer + 1), {
            exact: true,
          }).waitFor();
          await page.locator("footer").getByRole("button", {
            name: "Send",
            exact: true,
          }).waitFor();
        }));
        console.log("FabriChat is ready in two Chrome windows at", url);
        if (!args.verify) {
          console.log(
            "Close both windows to stop the server and discard the demo.",
          );
          await Promise.all(
            pages.map((page) => page.waitForEvent("close", { timeout: 0 })),
          );
        }
      },
      [],
      args.verify,
    )
  );
} finally {
  await Deno.remove(temp, { recursive: true });
}
