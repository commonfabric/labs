/** Verifies that both social patterns read the same private home in Chrome. */

import { expect } from "@std/expect";
import { resolve } from "@std/path";

import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import { chrome, withShell } from "./browser.ts";
import { buildConversation } from "./fabrichat-browser.ts";

/** Installs three independent Rust roots with no local identity bindings. */
async function prepare(dir: string) {
  const patternLanguage = resolve(
    import.meta.dirname!,
    "../../../base/pattern-language",
  );
  for (
    const [name, folder] of [["profile", "profile"], ["poll", "lunch-poll"]]
  ) {
    await build(
      resolve(patternLanguage, folder, "main.tsx"),
      dir + "/" + name,
      undefined,
      undefined,
      true,
    );
  }
  await buildConversation(dir + "/room");
}

/** Exercises the actual CLI, including its private native listeners. */
async function verify(dir: string) {
  await withShell([
    "runtime/client/scripts/space-demo.ts",
    "--space",
    "demo",
    "--port",
    "0",
    "--cache-assets",
    "--home-root",
    dir + "/profile",
    "--fixture",
    "room",
    "--fixture",
    "poll",
    "room=" + dir + "/room",
    "poll=" + dir + "/poll",
  ], (address) =>
    chrome(async (alice) => {
      const browser = alice.context().browser()!;
      const pages = [alice, await (await browser.newContext()).newPage()];
      let expectingRefusal = false;
      const failed = Promise.withResolvers<never>();
      const fault = (e: unknown) => failed.reject(new Error(String(e)));
      /** Observes every connection from before navigation through the last gesture. */
      async function open(viewer: number, path: string) {
        const page = path === "/home"
          ? pages[viewer]
          : await pages[viewer].context().newPage();
        page.setDefaultTimeout(6000);
        page.on("pageerror", fault);
        page.on("console", (msg) => {
          if (msg.type() === "error") fault(msg.text());
        });
        const connected = page.waitForEvent("websocket");
        page.on("websocket", (socket) => {
          socket.on("socketerror", fault);
          socket.on("close", () => fault("Disconnected " + path));
          socket.on("framereceived", ({ payload }) => {
            if (typeof payload === "string") return;
            const msg = decodeServerMessage(new Uint8Array(payload));
            if (msg.kind !== "frame") return;
            for (const outcome of msg.outcomes) {
              if (
                outcome.kind === "refused" && expectingRefusal &&
                viewer === 0 &&
                path === "/demo/room"
              ) {
                expectingRefusal = false;
              } else if (outcome.kind !== "committed") {
                fault(JSON.stringify(outcome));
              }
            }
          });
        });

        const response = await page.goto(
          "http://" + address + path + "?viewer=" + viewer,
        );
        expect(response?.status()).toBe(200);
        const socket = await connected;
        await page.locator("body[data-ready=true]").waitFor();
        return {
          page,
          click: (name: string) =>
            commitGesture(
              socket,
              () => page.getByRole("button", { name, exact: true }).click(),
            ),
          socket,
        };
      }
      /** Checks cold reads, committed edits, refusal and live profile updates. */
      async function exercise() {
        const names = ["Alice", "Bob"];
        const blank = await open(0, "/demo/room");
        expect(
          await blank.page.getByRole("button", { name: "Send", exact: true })
            .isDisabled(),
        ).toBe(true);
        await blank.page.getByText(/Set a display name in your home profile/)
          .waitFor();
        const homes = [];
        const chats = [];
        const polls = [];
        for (const [i, name] of names.entries()) {
          const home = await open(i, "/home");
          homes.push(home);
          await home.page.locator("cf-input input").fill(name);
          await home.click("Save name");
          await home.page.getByText("Display name · " + name).waitFor();
          const chat = await open(i, "/demo/room");
          chats.push(chat);
          const id = await home.page.getByLabel("Development identity")
            .inputValue();
          expect(
            await chat.page.getByLabel("Development identity").inputValue(),
          ).toBe(id);

          expect(
            await chat.page.getByRole("button", { name: "Send", exact: true })
              .isEnabled(),
          ).toBe(true);
          expect(
            await chat.page.locator("nav").getByText(name, { exact: true })
              .count(),
          ).toBe(1);
          const poll = await open(i, "/demo/poll");
          expect(
            await poll.page.getByLabel("Development identity").inputValue(),
          ).toBe(id);
          polls.push(poll);
          await poll.page.getByText("Join as " + name).waitFor();
        }
        for (const [i, chat] of chats.entries()) {
          const draft = chat.page.locator("footer textarea");
          const message = "Hello from " + names[i];
          await draft.fill(message);
          if (i === 0) {
            await chat.click("Send");
          } else {
            await commitGesture(
              chat.socket,
              () => draft.press("Control+Enter"),
            );
          }
          const article = chats[1 - i].page.locator("article").filter({
            hasText: message,
          });
          await article.getByText(names[i], { exact: true }).waitFor();
          await chat.page.locator("article").getByText(message, { exact: true })
            .waitFor();

          expect(await draft.inputValue()).toBe("");
          console.log("sent", message, "cleared");
        }
        const [first, second] = chats;
        const draft = first.page.locator("footer textarea");
        await draft.fill("   ");
        expectingRefusal = true;
        const refused = first.socket.waitForEvent(
          "framereceived",
          ({ payload }) => {
            if (typeof payload === "string") return false;
            const msg = decodeServerMessage(new Uint8Array(payload));
            return msg.kind === "frame" &&
              msg.outcomes.some((outcome) => outcome.kind === "refused");
          },
        );
        await first.page.getByRole("button", { name: "Send", exact: true })
          .click();
        await refused;
        await first.click("1 reply");
        expect(await draft.inputValue()).toBe("   ");
        await second.click("1 reply");
        const reply = second.page.locator("aside textarea");
        await reply.fill("In the thread");
        // A press on a reviewed control counts when it has stood for 500 ms.
        await second.page.waitForTimeout(500);
        await second.click("Reply in thread");
        await first.page.locator("aside article").filter({
          hasText: "In the thread",
        }).getByText("Bob", { exact: true }).waitFor();
        await second.page.locator("aside").getByText("In the thread").waitFor();
        expect(await reply.inputValue()).toBe("");
        console.log("thread reply cleared");
        await first.click("Close thread");
        await first.click("● Amara");
        await first.page.getByRole("heading", { name: "Amara" }).waitFor();
        expect(await draft.inputValue()).toBe("");
        const [a, b] = polls;
        for (const poll of polls) {
          await poll.click("Join the poll with your profile");
        }
        const input = a.page.locator(
          'cf-input[aria-label="Option title"] input',
        );
        await input.fill("Noodles");
        await input.press("Enter");
        await b.page.locator('article[title="Noodles"]').waitFor();
        expect(await input.inputValue()).toBe("");
        await a.click("Love it");
        await b.click("Okay with it");
        for (const poll of polls) {
          await poll.page.getByText(/2 votes today/).waitFor();
          await poll.page.getByText(/1 love it · 1 okay with it/).waitFor();
          for (const name of names) {
            expect(
              await poll.page.locator('header [title="' + name + '"]').count(),
            ).toBe(1);
          }
        }
        await homes[0].page.locator("cf-input input").fill("Alicia");
        await homes[0].click("Save name");
        await first.page.locator("nav").getByText("Alicia", { exact: true })
          .waitFor();
        expect(
          await second.page.locator("nav").getByText("Bob", { exact: true })
            .count(),
        ).toBe(1);
        await blank.page.locator("nav").getByText("Alicia", { exact: true })
          .waitFor();
        console.log(
          browser.version(),
          "two votes, zero console, page or socket errors",
        );
      }
      await Promise.race([exercise(), failed.promise]);
    }));
}

const [mode, output] = Deno.args;
if (mode === "--build" && output) {
  await prepare(resolve(output));
} else if (mode) {
  throw new Error("Usage: profile-smoke.ts [--build DIRECTORY]");
} else {
  const dir = await Deno.makeTempDir();
  try {
    await prepare(dir);
    await verify(dir);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
