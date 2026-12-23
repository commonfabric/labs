/** Read the register in fresh, isolated browser sessions after each live change. */

import { chromium } from "playwright-core";

const input: { url: string; keys: Record<string, string> } = JSON.parse(
  await Deno.readTextFile(Deno.args[0]),
);
const origin = new URL(input.url).origin;
const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: ["--use-mock-keychain", "--password-store=basic"],
});
const views = new Map<string, { text: string; rows: string[] }>();
try {
  for (const [actor, key] of Object.entries(input.keys)) {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 900 },
      locale: "en-US",
      reducedMotion: "reduce",
      acceptDownloads: false,
      serviceWorkers: "block",
    });
    await context.route(
      "**/*",
      (route) =>
        new URL(route.request().url()).origin === origin
          ? route.continue()
          : route.abort(),
    );
    await context.routeWebSocket(
      (url) => url.origin !== origin.replace(/^http/, "ws"),
      (socket) => socket.close(),
    );
    const page = await context.newPage();
    let error = false;
    page.on("pageerror", () => error = true);
    const main = page.locator(".cf-shell > main");
    const refusal = page.locator(
      "body > dialog.cf-shell-auth [role=alert], body > p, body > .cf-shell ~ p",
    ).filter({ visible: true });
    await page.goto(input.url, { waitUntil: "domcontentloaded" });
    await page.locator("body > dialog.cf-shell-auth").getByLabel(
      "Identity key file",
      { exact: true },
    ).setInputFiles(key);
    await main.locator(":scope > cf-theme").or(refusal).first().waitFor({
      state: "attached",
    });
    if (await refusal.count()) throw new Error("Register mount refused");
    // runner_process.run bounds the whole capture, including shutdown.
    // A stalled view is an infrastructure error at this checkpoint.
    await page.evaluate(async () => {
      const shell: typeof globalThis & {
        commonfabric?: { viewSettled: () => Promise<void> };
      } = globalThis;
      if (!shell.commonfabric) throw new Error("Shell unavailable");
      await shell.commonfabric.viewSettled();
      await document.fonts.ready;
    });
    if (error || await refusal.count() || !(await main.isVisible())) {
      throw new Error("Cannot read the settled register");
    }
    views.set(
      actor,
      await main.evaluate((root) => {
        // The largest block naming only one tool can hold its status and loan.
        // A date or borrower elsewhere on the page cannot satisfy that record.
        const rows: string[] = [];
        function collect(element: Element) {
          if (!(element instanceof HTMLElement)) return;
          if (getComputedStyle(element).display === "contents") {
            for (const child of element.children) collect(child);
            return;
          }
          if (
            !element.checkVisibility({
              visibilityProperty: true,
              opacityProperty: true,
            })
          ) return;
          const text = element.innerText.trim();
          const ids = new Set(text.match(/\bT\d+\b/g));
          if (ids.size === 1) rows.push(text);
          if (ids.size > 1) {
            for (const child of element.children) collect(child);
          }
        }
        if (!(root instanceof HTMLElement)) throw new Error("Missing main");
        collect(root);
        return { text: root.innerText.replace(/\s+/g, " ").trim(), rows };
      }),
    );
    await context.close();
  }
  await Deno.writeTextFile(
    Deno.args[1],
    JSON.stringify(Object.fromEntries(views)),
  );
} finally {
  await browser.close();
}
