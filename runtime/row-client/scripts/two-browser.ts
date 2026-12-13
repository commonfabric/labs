/** Exercises the compiled module through two independent Chrome sessions. */

import { parseArgs } from "@std/cli/parse-args";

import { chromium } from "playwright-core";

import { parseDid } from "../src/identity/mod.ts";
import { build } from "./build-browser.ts";

/** Waits for the actual bound port before creating either browser context. */
async function address(errors: ReadableStream<string>) {
  let buffer = "";
  for await (
    const chunk of errors.values({
      preventCancel: true,
    })
  ) {
    buffer += chunk;
    const match = buffer.match(/listening on (127\.0\.0\.1:\d+)\n/);
    if (match) return "http://" + match[1];
  }
  throw new Error(buffer || "Server failed to start");
}

/** Checks cross-session propagation, browser errors and socket lifetime. */
async function exercise(origin: string) {
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const errors: string[] = [];
  try {
    const sockets = [0, 0];
    const loads = [0, 0];
    const [alice, bob] = await Promise.all([0, 1].map(async (i) => {
      const page = await browser.newPage();
      page.setDefaultTimeout(10000);
      page.on("console", (msg) => {
        if (msg.type() === "error") errors.push(msg.text());
      });
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("load", () => loads[i]++);
      page.on("websocket", (socket) => {
        sockets[i]++;
        socket.on("close", () => errors.push("Disconnected " + i));
        socket.on("socketerror", (error) => errors.push(String(error)));
      });
      await page.goto(origin + "/?viewer=" + i);
      await page.getByText("Join poll", { exact: true }).waitFor();
      return page;
    }));
    const users = await Promise.all(
      [alice, bob].map((p) => p.locator("select").inputValue()),
    );
    if (
      new Set(users).size !== 2 ||
      users.some((id) => !parseDid(id))
    ) throw new Error("Expected two distinct principals");
    await alice.getByText("Join poll", { exact: true }).click();
    const input = alice.locator("cf-input input");
    await input.pressSequentially("Noodles");
    await input.press("Enter");
    await alice.getByText("green", { exact: true }).click();
    await bob.getByText("Noodles: 1 green, 0 yellow, 0 red", { exact: true })
      .waitFor();
    await bob.getByText("Join poll", { exact: true }).click();
    await bob.getByText("yellow", { exact: true }).click();
    for (const page of [alice, bob]) {
      await page.getByText("Noodles: 1 green, 1 yellow, 0 red", { exact: true })
        .waitFor();
      await page.getByText("Top choice: Noodles", { exact: true }).waitFor();
      for (const user of users) {
        await page.locator("main").getByText(user, { exact: true }).waitFor();
      }
    }
    if ([...loads, ...sockets].some((n) => n !== 1)) {
      throw new Error("Unexpected navigation or reconnect");
    }
    if (errors.length) throw new Error(errors.join("\n"));
    console.log(
      "Both principals converged on Noodles with 1 green and 1 yellow. No reloads, disconnects or errors.",
    );
  } catch (error) {
    console.error(errors);
    throw error;
  } finally {
    await browser.close();
  }
}

const usage = "Expected --compiler=ts or --compiler=rust";
const { compiler } = parseArgs(Deno.args, {
  string: ["compiler"],
  default: { compiler: "ts" },
  unknown() {
    throw new Error(usage);
  },
});
if (compiler !== "ts" && compiler !== "rust") {
  throw new Error(usage);
}
const dir = await Deno.makeTempDir();
try {
  const [cmd, ...args] = await build(
    "base/pattern-language/survey/lunch-poll/main.tsx",
    dir,
    "127.0.0.1:0",
    "runtime/row-client/demo/lunch-poll.json",
    false,
    undefined,
    compiler,
  );
  // HTTP serves the original file with debug data. First deliveries contain
  // only executable bytes, and both must identify the same installed plan.
  await Deno.writeFile(
    dir + "/instance.plan",
    await Deno.readFile(dir + "/instance.debug"),
    { append: true },
  );
  const server = new Deno.Command(cmd, { args, stderr: "piped" }).spawn();
  try {
    const stream = server.stderr.pipeThrough(new TextDecoderStream());
    const url = await address(stream);
    const drain = stream.pipeTo(
      new WritableStream({
        write(text) {
          console.error(text.trimEnd());
        },
      }),
    );
    try {
      await exercise(url);
    } finally {
      server.kill("SIGTERM");
      await drain;
    }
  } finally {
    await server.status;
  }
} finally {
  await Deno.remove(dir, { recursive: true });
}
