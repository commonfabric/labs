/** Headless Chrome smoke & screenshot runner for compiled-row evals. */

import { chromium, type Page } from "playwright-core";

interface SmokeItem {
  id: string;
  label: string;
  url: string;
  outDir: string;
  expectGuest?: boolean;
  probe?: Probe;
  probeError?: string;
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
    images: number;
    gradient: boolean;
    buttons: number;
    inputs: number;
    horizontalOverflowPx: number;
    scrollHeightPx: number;
    clientHeightPx: number;
  }>;
  alertText: string[];
  refusal: string;
}

interface Probe {
  goal: string;
  steps: Array<
    & { name: string; guest?: boolean }
    & ({ action: "click" } | { action: "fill" | "select"; value: string })
  >;
  expect: { guest?: boolean } & ({ text: string } | { button: string });
}

interface Interaction {
  status: "verified" | "failed" | "unverified" | "infra";
  probe?: Probe;
  completed: number;
  reason: string;
  after?: string;
}

const mainSelector = ".row-shell > main";
// The shell reports a refused subscription beside the shell before it
// can mount a view. A rejected action appears inside the mounted main.
const refusalSelector =
  ".row-shell > main > [role=alert], body > .row-shell ~ p";

async function settle(page: Page) {
  // The shell exposes this hook after mounting. It follows submitted
  // gestures through the server response and the resulting view update.
  await page.waitForFunction(
    (selector) =>
      typeof (globalThis as { commonfabric?: { viewSettled?: unknown } })
          .commonfabric?.viewSettled === "function" ||
      [...document.querySelectorAll<HTMLElement>(selector)].some((el) =>
        el.checkVisibility() && el.innerText.trim()
      ),
    refusalSelector,
  );
  await page.evaluate(async () => {
    const api = (globalThis as {
      commonfabric?: { viewSettled: () => Promise<void> };
    }).commonfabric;
    if (!api?.viewSettled) return;
    const timeout = AbortSignal.timeout(8000);
    await Promise.race([
      api.viewSettled(),
      new Promise((_, reject) =>
        timeout.addEventListener(
          "abort",
          () => reject(Error("View did not settle")),
        )
      ),
    ]);
    await document.fonts.ready;
  });
}

function scope(page: Page, guest?: boolean) {
  const main = page.locator(mainSelector);
  return guest ? main.frameLocator("cf-iframe iframe").locator("body") : main;
}

function expected(page: Page, outcome: Probe["expect"]) {
  const root = scope(page, outcome.guest);
  return ("button" in outcome
    ? root.getByRole("button", { name: outcome.button, exact: true })
    : root.getByText(outcome.text, { exact: true }))
    .filter({ visible: true });
}

async function act(page: Page, step: Probe["steps"][number]) {
  const root = scope(page, step.guest);
  const match = { name: step.name, exact: true };
  if (step.action === "click") {
    await root.getByRole("button", match).click();
  } else if (step.action === "select") {
    const field = root.getByRole("combobox", match).and(
      root.locator(step.guest ? "select" : "cf-select, select"),
    );
    if (await field.evaluate((el) => el.localName === "cf-select")) {
      // The host carries the name. The shadow select uses internal keys,
      // so resolve the exact displayed option before selecting its key.
      const select = field.locator("select");
      const value = await select.getByRole("option", {
        name: step.value,
        exact: true,
      }).evaluate((el) => (el as HTMLOptionElement).value);
      await select.selectOption({ value });
    } else {
      await field.selectOption({ value: step.value });
    }
  } else {
    const named = root.getByLabel(step.name, { exact: true })
      .or(root.getByRole("textbox", match))
      .or(root.getByRole("spinbutton", match));
    // Row components own the accessible name and forward editing to a
    // native control in their shadow root. Keep strict matching across
    // native and component fields, including when both have the same name.
    const input = "input:not([type=file])";
    const native = named.and(root.locator(input + ",textarea"));
    const field = step.guest ? native : native
      .or(named.and(root.locator("cf-input")).locator(input))
      .or(named.and(root.locator("cf-textarea")).locator("textarea"));
    await field.fill(step.value);
    await field.blur();
  }
}

async function probeInteraction(
  page: Page,
  item: SmokeItem,
): Promise<Interaction> {
  const probe = item.probe;
  let completed = 0;
  const result = (status: Interaction["status"], reason: string) => ({
    status,
    reason,
    completed,
    probe,
  });
  if (!probe) return result("unverified", item.probeError ?? "missing_probe");
  if (
    (probe.expect.guest || probe.steps.some((s) => s.guest)) &&
    await page.locator(mainSelector + " cf-iframe iframe").count() !== 1
  ) {
    return result("unverified", "guest_frame_not_unique");
  }
  const outcome = expected(page, probe.expect);
  const refusal = page.locator(refusalSelector).filter({ visible: true });
  try {
    for (const step of probe.steps) {
      if (completed === probe.steps.length - 1 && await outcome.count()) {
        return result("unverified", "outcome_already_visible");
      }
      await act(page, step);
      completed++;
      if (page.url() !== item.url) {
        return result("unverified", "unexpected_navigation");
      }
      await settle(page);
      if (await refusal.count()) {
        return result("failed", await refusal.first().innerText());
      }
    }
    // Guest updates can follow the shell acknowledgement.
    await outcome.waitFor({ state: "visible" });
    await settle(page);
    if (await refusal.count()) {
      return result("failed", await refusal.first().innerText());
    }
    if (page.url() !== item.url) {
      return result("unverified", "unexpected_navigation");
    }
    if (await outcome.count() !== 1) {
      return result("unverified", "ambiguous_outcome");
    }
    return result("verified", "new_visible_outcome");
  } catch (err) {
    const message = err instanceof Error
      ? err.message.split("\n")[0]
      : String(err);
    if (page.isClosed()) return result("infra", message);
    if (await refusal.count()) {
      return result("failed", await refusal.first().innerText());
    }
    if (message.includes("View did not settle")) {
      return result("infra", message);
    }
    if (completed === probe.steps.length && !await outcome.count()) {
      return result("failed", "expected_outcome_missing");
    }
    return result("unverified", message);
  }
}
async function measureViewport(
  page: Page,
  width: number,
  height: number,
): Promise<ViewportMetrics> {
  const mainMetrics = await page.evaluate(
    ({ mainSelector, refusalSelector }) => {
      const main = document.querySelector<HTMLElement>(mainSelector);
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
      const mainText = (main?.innerText ?? "").replace(/\s+/g, " ").trim();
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
          headings:
            document.querySelectorAll("main h1, main h2, main h3").length,
          tables: document.querySelectorAll("main table").length,
          cfIframes: cfIframes.length,
        },
        cfIframeRects,
        alertText: alerts,
        refusal: [...document.querySelectorAll<HTMLElement>(refusalSelector)]
          .filter((el) => el.checkVisibility())
          .map((el) => el.innerText.trim()).join(" ").trim(),
      };
    },
    { mainSelector, refusalSelector },
  );

  const guestFrames: ViewportMetrics["guestFrames"] = [];
  for (const frame of page.mainFrame().childFrames()) {
    const m = await frame.evaluate(() => {
      const text = (document.body?.innerText ?? "").replace(/\s+/g, " ").trim();
      const docEl = document.documentElement;
      return {
        textLen: text.length,
        textSample: text.slice(0, 200),
        // A decorative guest can paint the entire scene as a CSS gradient.
        gradient: !text && [...document.querySelectorAll("*")].some((el) => {
          if (
            !el.checkVisibility({
              opacityProperty: true,
              visibilityProperty: true,
            })
          ) return false;
          const rect = el.getBoundingClientRect();
          return rect.height > 0 && rect.width > 0 &&
            getComputedStyle(el).backgroundImage.includes("gradient(");
        }),
        images: [...document.images].filter((el) =>
          el.naturalWidth > 0 && el.checkVisibility() &&
          el.getClientRects().length
        ).length,
        svgs: [...document.querySelectorAll("svg")].filter((el) =>
          el.checkVisibility() && el.getClientRects().length
        ).length,
        canvases: [...document.querySelectorAll("canvas")].filter((el) =>
          el.checkVisibility() && el.getClientRects().length
        ).length,
        buttons: [...document.querySelectorAll("button")].filter((el) =>
          el.checkVisibility() && el.getClientRects().length
        ).length,
        inputs:
          [...document.querySelectorAll("input, textarea, select")].filter(
            (el) =>
              el.checkVisibility() && el.getClientRects().length,
          ).length,
        horizontalOverflowPx: Math.max(
          0,
          Math.round((docEl?.scrollWidth ?? 0) - (docEl?.clientWidth ?? 0)),
        ),
        scrollHeightPx: Math.round(docEl?.scrollHeight ?? 0),
        clientHeightPx: Math.round(docEl?.clientHeight ?? 0),
      };
    });
    guestFrames.push(m);
  }

  return {
    viewport: { width, height },
    ...mainMetrics,
    guestFrames,
  };
}

function checkViewport(
  metrics: ViewportMetrics,
  item: SmokeItem,
  viewport: string,
  errors: string[],
  warnings: string[],
) {
  const {
    mainRect,
    mainTextLen,
    cfIframeRects,
    guestFrames,
    alertText,
    horizontalOverflowPx,
  } = metrics;
  const fail = (message: string) => errors.push(viewport + "_" + message);
  if (
    !mainRect || !mainRect.width || !mainRect.height ||
    (!mainTextLen && !guestFrames.length)
  ) fail("blank_render");
  if (item.expectGuest && !cfIframeRects.length) fail("missing_guest_frame");
  if (cfIframeRects.length !== guestFrames.length) {
    fail("unmounted_guest_frame");
  }
  for (const rect of cfIframeRects) {
    if (rect.height < 48 || rect.width < 180) {
      fail("collapsed_guest_frame:" + rect.width + "x" + rect.height);
    }
  }
  for (const frame of guestFrames) {
    if (
      !frame.textLen && !frame.svgs && !frame.canvases && !frame.buttons &&
      !frame.inputs && !frame.gradient && !frame.images
    ) fail("empty_guest_frame");
    if (frame.horizontalOverflowPx > 4) {
      warnings.push(
        viewport + "_guest_horizontal_overflow:" + frame.horizontalOverflowPx +
          "px",
      );
    }
  }
  if (metrics.refusal) fail("shell_error:" + metrics.refusal.slice(0, 160));
  for (const text of alertText) {
    warnings.push(viewport + "_alert:" + text.slice(0, 80));
  }
  if (horizontalOverflowPx > 4) {
    warnings.push(
      viewport + "_horizontal_overflow:" + horizontalOverflowPx + "px",
    );
  }
}

async function capture(
  page: Page,
  item: SmokeItem,
  name: "desktop" | "mobile",
) {
  const size = name === "desktop"
    ? { width: 1280, height: 840 }
    : { width: 390, height: 844 };
  await page.setViewportSize(size);
  await settle(page);
  const guests = page.locator(mainSelector + " cf-iframe");
  for (const frame of await guests.all()) {
    const body = frame.frameLocator("iframe").locator("body");
    await body.locator(":is(button,input,canvas,svg):visible")
      .or(body.getByText(/\S/).filter({ visible: true }))
      .first().waitFor({ state: "visible", timeout: 4000 }).catch(() => {});
  }
  const metrics = await measureViewport(page, size.width, size.height);
  await page.screenshot({
    path: item.outDir + "/" + name + ".png",
    fullPage: false,
  });
  return metrics;
}

async function main() {
  const [manifestPath, outputPath] = Deno.args;
  const manifest: Manifest = JSON.parse(await Deno.readTextFile(manifestPath));
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const results = [];
  try {
    for (const item of manifest.items) {
      const context = await browser.newContext({
        viewport: { width: 1280, height: 840 },
        deviceScaleFactor: 1,
        locale: "en-US",
        timezoneId: "UTC",
        colorScheme: "light",
        reducedMotion: "reduce",
        acceptDownloads: false,
      });
      await context.route("**/*", (route) => {
        const url = new URL(route.request().url());
        return url.origin === manifest.serverOrigin || url.protocol === "data:"
          ? route.continue()
          : route.abort();
      });
      await context.routeWebSocket(
        (url) => url.origin !== manifest.serverOrigin.replace(/^http/, "ws"),
        (socket) => socket.close(),
      );
      const page = await context.newPage();
      page.setDefaultTimeout(8000);
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on("console", (msg) => {
        if (msg.type() === "error") consoleErrors.push(msg.text());
      });
      page.on("pageerror", (err) => pageErrors.push(err.message));
      const errors: string[] = [];
      const warnings: string[] = [];
      const common = {
        id: item.id,
        label: item.label,
        url: item.url,
        errors,
        warnings,
        consoleErrors,
        pageErrors,
      };
      let record;
      try {
        await page.goto(item.url, {
          waitUntil: "domcontentloaded",
          timeout: 20000,
        });
        const keyInput = page.locator("body > dialog.row-auth").getByLabel(
          "Identity key file",
          { exact: true },
        );
        await keyInput.setInputFiles(manifest.ownerKeyPath);
        await keyInput.waitFor({ state: "detached" });
        const desktop = await capture(page, item, "desktop");
        const mobile = await capture(page, item, "mobile");
        checkViewport(desktop, item, "desktop", errors, warnings);
        checkViewport(mobile, item, "mobile", errors, warnings);
        if (pageErrors.length) errors.push("page_error:" + pageErrors.length);
        if (consoleErrors.length) {
          errors.push("console_error:" + consoleErrors.length);
        }
        let interaction: Interaction = {
          status: "unverified",
          completed: 0,
          reason: "render_failed",
        };
        if (!errors.length) {
          await page.setViewportSize(desktop.viewport);
          await settle(page);
          page.setDefaultTimeout(3000);
          interaction = await probeInteraction(page, item);
          if (
            interaction.completed &&
            interaction.reason !== "unexpected_navigation"
          ) {
            const target = scope(page, item.probe?.expect.guest);
            interaction.after = (await target.ariaSnapshot().catch(() => ""))
              .slice(0, 4000);
          }
          if (pageErrors.length || consoleErrors.length) {
            interaction = {
              ...interaction,
              status: "failed",
              reason: "browser_error_during_interaction",
            };
          }
        }
        record = {
          ...common,
          passed: errors.length === 0,
          status: errors.length ? "failed" : "verified",
          interaction,
          desktop,
          mobile,
          desktopPng: item.outDir + "/desktop.png",
          mobilePng: item.outDir + "/mobile.png",
        };
      } catch (err) {
        errors.push("smoke_exception");
        record = {
          ...common,
          passed: false,
          status: pageErrors.length ? "failed" : "infra",
          exception: err instanceof Error ? err.message : String(err),
        };
      } finally {
        await context.close();
      }
      results.push(record);
      await Deno.writeTextFile(
        item.outDir + "/browser_smoke.json",
        JSON.stringify(record, null, 2) + "\n",
      );
    }
    await Deno.writeTextFile(
      outputPath,
      JSON.stringify(results, null, 2) + "\n",
    );
  } finally {
    // Chrome can exit before Playwright acknowledges shutdown. The caller
    // recovers completed per-item records if the driver fails to close.
    const timeout = setTimeout(() => {
      console.error("Timed out closing Chrome");
      Deno.exit(1);
    }, 10_000);
    try {
      await browser.close();
    } finally {
      clearTimeout(timeout);
    }
  }
}

await main();
