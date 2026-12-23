/** Measure an ordinary ballot while the disposable deployment is stopped. */
import { expect } from "@std/expect";
import { webkit } from "../../../runtime/client/integration/browser.ts";
import { openRenderer } from "./session.ts";
import { installChannel } from "./test-channel.ts";

const [flag, directory] = Deno.args;
if (flag !== "--disposable" || !directory) {
  throw new Error("Expected --disposable DIR");
}
// Only the driver has this control channel. WebKit sees the render bridge.
async function delay(command: "H" | "R") {
  const byte = new Uint8Array([command.charCodeAt(0)]);
  await Deno.stdout.write(byte);
  expect(await Deno.stdin.read(byte)).toBe(1);
  expect(byte[0]).toBe(command.charCodeAt(0));
}

const { sources } = JSON.parse(
  await Deno.readTextFile(directory + "/catalog.json"),
);
const { ffi, session, mount } = openRenderer(
  directory,
  "target",
  console.error,
);
try {
  await webkit(async (page) => {
    await installChannel(page);
    const view = await mount(page, sources.poll);
    try {
      // Simulate the host declining more previews than the page can hold.
      // Each same-sequence response must release the unsent capture.
      for (let i = 0; i < 33; i++) {
        const { display, seq } = await view.click("Clear vote");
        expect(display).toBeGreaterThan(0);
        await view.show(
          { kind: "display", seq, ended: [display] },
          "display",
          "ended",
        );
      }
      // Retiring the first preview must not undo a new one on the same tally.
      const first = await view.click("green");
      const seq = first.seq;
      await view.show(
        { kind: "display", seq, start: first.display },
        "display",
        "start",
      );
      const second = await view.click("red");
      await view.show(
        { kind: "display", seq, start: second.display, ended: [first.display] },
        "display",
        "start",
        "ended",
      );
      expect(await page.locator("ol span").textContent()).toBe(
        "Soup: 0 green, 0 yellow, 1 red",
      );
      await view.show(
        { kind: "display", seq, ended: [second.display] },
        "display",
        "ended",
      );
      // With nothing to clear, neither display transition can replace
      // a render or consume a frame acknowledgment.
      const clear = await view.click("Clear vote");
      expect(view.send(clear)).toBe(true);
      expect(await view.deliver("display", "start")).toEqual({
        kind: "display",
        seq: clear.seq,
        start: clear.display,
      });
      expect(await view.deliver("display", "ended")).toEqual({
        kind: "display",
        seq: clear.seq,
        ended: [clear.display],
      });
      const samples = await page.evaluateHandle(() => {
        const tally = document.querySelector("ol span")!;
        const times: number[] = [];
        document.addEventListener("click", () => {
          const start = performance.now();
          const before = tally.textContent;
          const observer = new MutationObserver(() => {
            if (tally.textContent === before) return;
            times.push(performance.now() - start);
            observer.disconnect();
          });
          observer.observe(tally, {
            subtree: true,
            childList: true,
            characterData: true,
          });
        }, true);
        return times;
      });
      const tally = page.locator("ol span");
      const count = 11;
      for (let i = 0; i < count; i++) {
        const green = i % 2 === 0;
        const color = green ? "green" : "red";
        const button = page.getByRole("button", { name: color, exact: true });
        const text = green
          ? "Soup: 1 green, 0 yellow, 0 red"
          : "Soup: 0 green, 0 yellow, 1 red";
        await delay("H");
        let id: number;
        try {
          const [event] = await Promise.all([
            view.receive().then(async (event) => {
              expect(event.kind).toBe("gesture");
              expect(event.display).toBeGreaterThan(0);
              expect(view.send(event)).toBe(true);
              const preview = await view.deliver("display", "start");
              expect(preview.start).toBe(event.display);
              expect(preview.seq).toBe(event.seq);
              return event;
            }),
            button.click({ timeout: 2500 }),
          ]);
          id = event.display;
          expect(await tally.textContent()).toBe(text);
          expect(await button.getAttribute("aria-pressed")).toBe("true");
          expect(await tally.getAttribute("aria-busy")).toBe("true");
        } finally {
          await delay("R");
        }
        expect((await view.deliver("changes", "ended")).ended).toEqual([id]);
        expect(await tally.getAttribute("aria-busy")).toBeNull();
        expect(await tally.textContent()).toBe(text);
      }
      const times = (await samples.jsonValue()).sort((a, b) => a - b);
      await samples.dispose();
      expect(times.length).toBe(count);
      const median = times[Math.floor(count / 2)];
      console.error(
        "WebKit held vote, click to tally in ms",
        times,
        "median",
        median,
        median <= 1000 / 60 ? "within 60 Hz budget" : "missed 60 Hz budget",
      );
    } finally {
      view.close();
    }
  });
} finally {
  ffi.ui_session_close(session);
}
