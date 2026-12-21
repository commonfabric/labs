/** Exercises the signed app session. Use only the disposable demo directory. */
import { expect } from "@std/expect";
import { resolve } from "@std/path";
import {
  type Page,
  webkit,
} from "../../../runtime/client/integration/browser.ts";
import { openRenderer } from "./session.ts";
import { installChannel } from "./test-channel.ts";

if (Deno.args[0] !== "--disposable" || !Deno.args[1]) {
  throw new Error("Expected --disposable DIR");
}
const here = resolve(Deno.args[1]);
const { sources } = JSON.parse(await Deno.readTextFile(here + "/catalog.json"));
const { ffi, session, mount } = openRenderer(here);

// Inspect the disposable renderer, without handing it any credentials to
// search for. The transport separately checks the fields on every delivery.
async function checkIsolation(page: Page) {
  const state = await page.evaluate(async () => {
    const host = document.defaultView!;
    return {
      local: host.localStorage.length,
      session: host.sessionStorage.length,
      cookies: document.cookie.length,
      databases: (await host.indexedDB.databases()).length,
      globals: Object.getOwnPropertyNames(host).filter((name) =>
        /privateKey|signingKey|sessionToken|delegation|^credentials$|^signer$/i
          .test(name)
      ),
    };
  });
  expect(state).toEqual({
    local: 0,
    session: 0,
    cookies: 0,
    databases: 0,
    globals: [],
  });
}

// WebKit records both timestamps on the same page clock. This interval
// includes the test driver's transport to the native host and back.
async function measureClicks(page: Page, count: number) {
  const samples = await page.evaluateHandle((count) => {
    const level = document.querySelector("main p")!;
    const times: number[] = [];
    const subscriptions = new AbortController();
    document.addEventListener("click", () => {
      const start = performance.now();
      const old = level.textContent;
      const changed = new MutationObserver(() => {
        if (level.textContent === old) return;
        changed.disconnect();
        times.push(performance.now() - start);
        if (times.length === count) subscriptions.abort();
      });
      changed.observe(level, {
        subtree: true,
        childList: true,
        characterData: true,
      });
    }, { capture: true, signal: subscriptions.signal });
    return times;
  }, count);
  return async () => {
    const times = await samples.jsonValue();
    await samples.dispose();
    return times.sort((a, b) => a - b);
  };
}

try {
  await webkit(async (page) => {
    await installChannel(page);
    const topics = await mount(page, sources.topics);
    try {
      const topic = page.locator("aside li button").first();
      const title = (await topic.innerText()).split(" · ")[0];
      await topic.click();
      const choose = await topics.receive();
      expect(choose.kind).toBe("gesture");
      expect(topics.send(choose)).toBe(true);
      await topics.deliver("changes");
      expect(await page.locator("article h2").innerText()).toBe(title);
      await checkIsolation(page);
      console.log("Opened a discussion in the original Topics UI in WebKit");
    } finally {
      topics.close();
    }
    // A direct copy of a private PerSession field must follow the reader.
    // Leave it unsubmitted so no durable row can supply the value.
    const draft = page.locator('cf-input[aria-label="Option title"] input');
    const poll = await mount(page, sources.poll);
    try {
      expect(await draft.inputValue()).toBe("");
      await draft.fill("Noodles");
      const input = await poll.receive();
      expect(input.kind).toBe("gesture");
      expect(poll.send(input)).toBe(true);
      await poll.deliver("changes");
      await checkIsolation(page);
    } finally {
      poll.close();
    }
    const left = await mount(page, sources.studio);
    const second = await page.context().newPage();
    try {
      await installChannel(second);
      const right = await mount(second, sources.studio);
      try {
        const count = 11;
        const readTimes = await measureClicks(page, count);
        for (let i = 0; i < count; i++) {
          const high = !(await page.locator("main").innerText()).includes(
            "90%",
          );
          const event = await left.click(high ? "High" : "Low");
          expect(event.kind).toBe("gesture");
          expect(left.send(event)).toBe(true);
          await Promise.all([
            left.deliver("changes"),
            right.deliver("changes"),
          ]);
          const actual = await page.locator("main").innerText();
          expect(actual).toContain(high ? "90%" : "20%");
          expect(await second.locator("main").innerText()).toEqual(actual);
        }
        const times = await readTimes();
        expect(times.length).toBe(count);
        console.log(
          `WebKit click to brightness text, loopback including test driver: median ${
            times[Math.floor(count / 2)]
          } ms, n=${count}`,
        );
        expect(right.send({ kind: "visibility", visible: false })).toBe(true);
        const goal = (await page.locator("main").innerText()).includes("90%")
          ? "Low"
          : "High";
        for (const level of [goal, goal === "High" ? "Low" : "High", goal]) {
          expect(left.send(await left.click(level))).toBe(true);
          await left.deliver("changes");
        }
        await new Promise((resolve) => setTimeout(resolve, 10_000));
        expect(right.send({ kind: "visibility", visible: true })).toBe(true);
        await right.deliver("changes");
        const brightness = goal === "High" ? "90" : "20";
        for (const surface of [page, second]) {
          expect(await surface.locator("main").innerText()).toContain(
            brightness + "%",
          );
        }
        const changed = await left.click("Lock this light");
        expect(changed.kind).toBe("review");
        expect(left.send({ ...changed, node: changed.node + 1 })).toBe(true);
        await left.deliver("cancelled");
        for (const confirmed of [false, true]) {
          const request = await left.click("Lock this light");
          expect(left.send(request)).toBe(true);
          const prompt = await left.next();
          expect(prompt.kind).toBe("confirm");
          expect(prompt.text).toContain("LockLight");
          expect(prompt.text).toContain(brightness);
          expect(left.send({ ...prompt, kind: "decision", confirmed: true }))
            .toBe(false);
          expect(
            ffi.ui_web_decide(
              left.host,
              BigInt(prompt.seq),
              BigInt(prompt.id),
              confirmed,
            ),
          ).toBe(true);
          await left.deliver("cancelled");
        }
        await left.deliver("changes");
        await right.deliver("changes");
        expect(await second.locator("main").innerText()).toContain("Locked");
        await Promise.all([checkIsolation(page), checkIsolation(second)]);
        console.log(
          "Verified two native mounts, ordinary input, rejected altered review, cancellation and approved lock",
        );
      } finally {
        right.close();
      }
    } finally {
      left.close();
      await second.close();
    }
    // The profile export in Lunch Poll uses a directory projection. It
    // shares the reader session even after all queued views have closed.
    const ballot = await mount(page, sources.poll);
    try {
      expect(await page.locator("ol span").innerText()).toContain("Soup");
      expect(await draft.inputValue()).toBe("Noodles");
      await checkIsolation(page);
    } finally {
      ballot.close();
    }
  });
} finally {
  ffi.ui_session_close(session);
  // The session drains on its own thread. Keep the library loaded until exit.
}
