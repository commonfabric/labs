/** Headless Chrome smoke & screenshot runner for compiled-row evals. */

import { chromium, type ConsoleMessage, type Page } from "playwright-core";

interface SmokeItem {
  id: string;
  label: string;
  url: string;
  outDir: string;
  expectGuest?: boolean;
}

interface Manifest {
  serverOrigin: string;
  ownerKeyPath: string;
  items: SmokeItem[];
}

interface ViewportMetrics {
  viewport: { width: number; height: number };
  horizontalOverflowPx: number;
  scrollHeightPx: number;
  mainRect: { x: number; y: number; width: number; height: number } | null;
  mainTextLen: number;
  mainTextSample: string;
  nativeControls: {
    buttons: number;
    inputs: number;
    links: number;
    headings: number;
    tables: number;
    cfIframes: number;
  };
  cfIframeRects: Array<{ width: number; height: number; x: number; y: number }>;
  guestFrames: Array<{
    textLen: number;
    textSample: string;
    svgs: number;
    canvases: number;
    buttons: number;
    inputs: number;
    horizontalOverflowPx: number;
    scrollHeightPx: number;
    clientHeightPx: number;
  }>;
  alertText: string[];
}

async function waitForSettled(page: Page, timeoutMs = 10000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ready = await page.evaluate(async () => {
      const cf = (globalThis as unknown as {
        commonfabric?: { viewSettled?: () => Promise<void> };
      }).commonfabric;
      if (cf?.viewSettled) {
        await cf.viewSettled();
      }
      const main = document.querySelector("main");
      if (!main) return false;
      const text = (main.textContent ?? "").trim();
      const iframes = document.querySelectorAll("cf-iframe").length;
      return text.length > 0 || iframes > 0;
    }).catch(() => false);
    if (ready) break;
    await page.waitForTimeout(150);
  }
  // If guest iframes exist, give them a moment to connect and paint.
  const hasGuests = await page.evaluate(() =>
    document.querySelectorAll("cf-iframe").length > 0
  )
    .catch(() => false);
  if (hasGuests) {
    const guestDeadline = Date.now() + 4000;
    while (Date.now() < guestDeadline) {
      const subFrames = page.frames().filter((f) => f !== page.mainFrame());
      if (subFrames.length > 0) {
        let allPainted = true;
        for (const f of subFrames) {
          const painted = await f.evaluate(() => {
            const text = (document.body?.innerText ?? "").trim();
            return text.length > 0 ||
              document.querySelectorAll("svg, canvas, button, input").length >
                0;
          }).catch(() => false);
          if (!painted) allPainted = false;
        }
        if (allPainted) {
          await page.waitForTimeout(250);
          break;
        }
      }
      await page.waitForTimeout(150);
    }
  } else {
    await page.waitForTimeout(250);
  }
}

async function measureViewport(
  page: Page,
  width: number,
  height: number,
): Promise<ViewportMetrics> {
  const mainMetrics = await page.evaluate(() => {
    const main = document.querySelector("main");
    const rect = main ? main.getBoundingClientRect() : null;
    const cfIframes = [...document.querySelectorAll("cf-iframe")];
    const cfIframeRects = cfIframes.map((el) => {
      const inner = el.shadowRoot?.querySelector("iframe") ?? el;
      const r = inner.getBoundingClientRect();
      return {
        x: Math.round(r.x),
        y: Math.round(r.y),
        width: Math.round(r.width),
        height: Math.round(r.height),
      };
    });
    const alerts = [...document.querySelectorAll('[role="alert"]')]
      .map((el) => (el.textContent ?? "").trim())
      .filter(Boolean);
    const mainText = (main?.textContent ?? "").replace(/\s+/g, " ").trim();
    return {
      horizontalOverflowPx: Math.max(
        0,
        Math.round(
          document.documentElement.scrollWidth -
            document.documentElement.clientWidth,
        ),
      ),
      scrollHeightPx: Math.round(document.documentElement.scrollHeight),
      mainRect: rect
        ? {
          x: Math.round(rect.x),
          y: Math.round(rect.y),
          width: Math.round(rect.width),
          height: Math.round(rect.height),
        }
        : null,
      mainTextLen: mainText.length,
      mainTextSample: mainText.slice(0, 240),
      nativeControls: {
        buttons:
          document.querySelectorAll("main button, main cf-button").length,
        inputs: document.querySelectorAll(
          "main input, main textarea, main select, main cf-input, main cf-textarea",
        ).length,
        links: document.querySelectorAll("main a").length,
        headings: document.querySelectorAll("main h1, main h2, main h3").length,
        tables: document.querySelectorAll("main table").length,
        cfIframes: cfIframes.length,
      },
      cfIframeRects,
      alertText: alerts,
    };
  });

  const guestFrames: ViewportMetrics["guestFrames"] = [];
  for (const frame of page.frames()) {
    if (frame === page.mainFrame()) continue;
    const m = await frame.evaluate(() => {
      const text = (document.body?.innerText ?? "").replace(/\s+/g, " ").trim();
      const docEl = document.documentElement;
      return {
        textLen: text.length,
        textSample: text.slice(0, 200),
        svgs: document.querySelectorAll("svg").length,
        canvases: document.querySelectorAll("canvas").length,
        buttons: document.querySelectorAll("button").length,
        inputs: document.querySelectorAll("input, textarea, select").length,
        horizontalOverflowPx: Math.max(
          0,
          Math.round((docEl?.scrollWidth ?? 0) - (docEl?.clientWidth ?? 0)),
        ),
        scrollHeightPx: Math.round(docEl?.scrollHeight ?? 0),
        clientHeightPx: Math.round(docEl?.clientHeight ?? 0),
      };
    }).catch(() => null);
    if (m) guestFrames.push(m);
  }

  return {
    viewport: { width, height },
    ...mainMetrics,
    guestFrames,
  };
}

async function main() {
  const [manifestPath, outputPath] = Deno.args;
  if (!manifestPath || !outputPath) {
    console.error("Usage: browser_smoke.ts <manifest.json> <output.json>");
    Deno.exit(2);
  }
  const manifest: Manifest = JSON.parse(await Deno.readTextFile(manifestPath));
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });

  const results: Record<string, unknown>[] = [];
  try {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 840 },
      deviceScaleFactor: 1,
    });
    const page = await context.newPage();

    // Authenticate once using the owner key file if the shell shows sign-in.
    let signedIn = false;
    for (const item of manifest.items) {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      const onConsole = (msg: ConsoleMessage) => {
        if (msg.type() === "error") consoleErrors.push(msg.text());
      };
      const onPageError = (err: Error) => {
        pageErrors.push(err.message || String(err));
      };
      page.on("console", onConsole);
      page.on("pageerror", onPageError);

      try {
        await page.setViewportSize({ width: 1280, height: 840 });
        await page.goto(item.url, {
          waitUntil: "domcontentloaded",
          timeout: 20000,
        });
        if (!signedIn) {
          const keyInput = page.getByLabel("Identity key file");
          const needsAuth = await keyInput.waitFor({
            state: "attached",
            timeout: 4000,
          })
            .then(() => true)
            .catch(() => false);
          if (needsAuth) {
            await keyInput.setInputFiles(manifest.ownerKeyPath);
            await keyInput.waitFor({ state: "detached", timeout: 10000 }).catch(
              () => {},
            );
          }
          signedIn = true;
        }

        await waitForSettled(page);
        const desktop = await measureViewport(page, 1280, 840);
        const desktopPng = `${item.outDir}/desktop.png`;
        await page.screenshot({ path: desktopPng, fullPage: false });

        await page.setViewportSize({ width: 390, height: 844 });
        await page.waitForTimeout(350);
        await page.evaluate(async () => {
          const cf = (globalThis as unknown as {
            commonfabric?: { viewSettled?: () => Promise<void> };
          }).commonfabric;
          if (cf?.viewSettled) await cf.viewSettled();
        }).catch(() => {});
        const mobile = await measureViewport(page, 390, 844);
        const mobilePng = `${item.outDir}/mobile.png`;
        await page.screenshot({ path: mobilePng, fullPage: false });

        const errors: string[] = [];
        const warnings: string[] = [];
        if (pageErrors.length) errors.push(`page_error:${pageErrors.length}`);
        if (consoleErrors.length) {
          errors.push(`console_error:${consoleErrors.length}`);
        }
        const totalGuestPaint = desktop.guestFrames.reduce(
          (acc, f) => acc + f.textLen + f.svgs + f.canvases + f.buttons,
          0,
        );
        if (desktop.mainTextLen === 0 && totalGuestPaint === 0) {
          errors.push("blank_render");
        }
        if (item.expectGuest && desktop.nativeControls.cfIframes === 0) {
          errors.push("missing_guest_frame");
        }
        for (const rect of desktop.cfIframeRects) {
          if (rect.height < 48 || rect.width < 180) {
            errors.push(`collapsed_guest_frame:${rect.width}x${rect.height}`);
          }
        }
        if (desktop.nativeControls.cfIframes > 0 && totalGuestPaint === 0) {
          errors.push("empty_guest_frame");
        }
        if (desktop.alertText.length) {
          warnings.push(`alert:${desktop.alertText[0].slice(0, 80)}`);
        }
        if (desktop.horizontalOverflowPx > 4) {
          warnings.push(
            `desktop_horizontal_overflow:${desktop.horizontalOverflowPx}px`,
          );
        }
        if (mobile.horizontalOverflowPx > 4) {
          warnings.push(
            `mobile_horizontal_overflow:${mobile.horizontalOverflowPx}px`,
          );
        }

        const record = {
          id: item.id,
          label: item.label,
          url: item.url,
          passed: errors.length === 0,
          errors,
          warnings,
          consoleErrors,
          pageErrors,
          desktop,
          mobile,
          desktopPng,
          mobilePng,
        };
        await Deno.writeTextFile(
          `${item.outDir}/browser_smoke.json`,
          JSON.stringify(record, null, 2) + "\n",
        );
        results.push(record);
      } catch (err) {
        const record = {
          id: item.id,
          label: item.label,
          url: item.url,
          passed: false,
          errors: ["smoke_exception"],
          warnings: [],
          consoleErrors,
          pageErrors,
          exception: err instanceof Error ? err.message : String(err),
        };
        await Deno.writeTextFile(
          `${item.outDir}/browser_smoke.json`,
          JSON.stringify(record, null, 2) + "\n",
        );
        results.push(record);
      } finally {
        page.off("console", onConsole);
        page.off("pageerror", onPageError);
      }
    }
  } finally {
    await browser.close();
  }

  await Deno.writeTextFile(outputPath, JSON.stringify(results, null, 2) + "\n");
}

await main();
