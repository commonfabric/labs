/** Headless Chrome smoke & screenshot runner for compiled-row evals. */

import { chromium, errors, type Page } from "playwright-core";

interface SmokeItem {
  id: string;
  label: string;
  url: string;
  outDir: string;
  expectGuest?: boolean;
  visible?: string[] | null;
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
  missingText?: string[];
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
  guestAfterClick?: "visible" | "transient";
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
  guestMount?: { attached: number; loaded: number; detached: number };
}

const mainSelector = ".row-shell > main";
// The shell reports a refused subscription above the view, or beside a page
// that it does not show. A rejected action appears in the column of messages of
// the views. The shell of an older checkout puts it inside the mounted main.
const refusalSelector = ".cf-notices [role=alert], " +
  ".row-shell > main > [role=alert], .row-shell > .row-messages p, " +
  "body > .row-shell ~ p";

async function settle(page: Page) {
  if (await page.locator(refusalSelector).filter({ visible: true }).count()) {
    return;
  }
  await page.evaluate(async () => {
    const shell: typeof globalThis & {
      commonfabric?: { viewSettled?: () => Promise<void> };
    } = globalThis;
    if (!shell.commonfabric?.viewSettled) {
      throw new Error("The shell has no view settlement hook");
    }
    await shell.commonfabric.viewSettled();
    await document.fonts.ready;
  });
}

// A server that restricts the scripts of the shell's page serves a document
// in which the shell places each guest. An older checkout has none, and its
// shell embeds the guest itself.
async function servesHolder(page: Page, origin: string) {
  const response = await page.request.get(origin + "/.guest");
  const policy = response.headers()["content-security-policy"];
  await response.dispose();
  return policy?.startsWith("sandbox") ?? false;
}

function scope(page: Page, held: boolean, guest?: boolean) {
  const main = page.locator(mainSelector);
  if (!guest) return main;
  const frame = main.frameLocator("cf-iframe iframe");
  return (held ? frame.frameLocator("iframe") : frame).locator("body");
}

function expected(page: Page, held: boolean, outcome: Probe["expect"]) {
  const root = scope(page, held, outcome.guest);
  return ("button" in outcome
    ? root.getByRole("button", { name: outcome.button, exact: true })
    : root.getByText(outcome.text, { exact: true }))
    .filter({ visible: true });
}

async function act(
  page: Page,
  held: boolean,
  step: Probe["steps"][number],
  fromGuest: boolean,
) {
  const root = scope(page, held, step.guest);
  const match = { name: step.name, exact: true };
  // A preceding guest action can still be updating a native control.
  const settled = !step.guest && !fromGuest;
  if (step.action === "click") {
    const button = root.getByRole("button", match);
    if (settled && await button.count() !== 1) {
      throw new Error("Expected one named button");
    }
    await button.click();
  } else if (step.action === "select") {
    const field = root.getByRole("combobox", match).and(
      root.locator(step.guest ? "select" : "cf-select, select"),
    );
    if (settled && await field.count() !== 1) {
      throw new Error("Expected one named dropdown");
    }
    if (await field.evaluate((el) => el.localName === "cf-select")) {
      // The host carries the name. The shadow select uses internal keys,
      // so resolve the exact displayed option before selecting its key.
      const select = field.locator("select");
      const option = select.getByRole("option", {
        name: step.value,
        exact: true,
      });
      if (settled && await option.count() !== 1) {
        throw new Error("Expected one option");
      }
      const value = await option.evaluate((el) => {
        if (!(el instanceof HTMLOptionElement)) {
          throw new Error("Expected an option");
        }
        return el.value;
      });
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
    if (settled && await field.count() !== 1) {
      throw new Error("Expected one named text field");
    }
    await field.fill(step.value);
    await field.blur();
  }
}

// Read the host in the document while it is connected. A transient guest
// can finish and detach before a round trip through the browser driver.
function observeGuest(page: Page) {
  return page.locator(mainSelector).evaluateHandle((main) => {
    const frames = new Set<HTMLIFrameElement>();
    const loaded = new Set<HTMLIFrameElement>();
    const closed = Promise.withResolvers<void>();
    const observer = new MutationObserver(() => {
      if ([...frames].some((frame) => !frame.isConnected)) closed.resolve();
      for (const host of main.querySelectorAll("cf-iframe")) {
        const root = host.shadowRoot ?? host;
        if (host.shadowRoot) {
          observer.observe(root, { childList: true, subtree: true });
        }
        for (const frame of root.querySelectorAll("iframe")) {
          if (!frame.contentWindow || frames.has(frame)) continue;
          frames.add(frame);
          frame.addEventListener("load", () => loaded.add(frame), {
            once: true,
          });
        }
      }
    });
    observer.observe(main, { childList: true, subtree: true });
    return {
      closed: closed.promise,
      read: () => ({
        attached: frames.size,
        loaded: loaded.size,
        detached: [...frames].filter((f) => !f.isConnected).length,
      }),
      stop: () => {
        observer.disconnect();
        closed.resolve();
      },
    };
  });
}

async function probeInteraction(
  page: Page,
  held: boolean,
  item: SmokeItem,
): Promise<Interaction> {
  const probe = item.probe;
  let completed = 0;
  let guestMount: Interaction["guestMount"];
  const result = (status: Interaction["status"], reason: string) => ({
    status,
    reason,
    completed,
    probe,
    guestMount,
  });
  if (!probe) return result("unverified", item.probeError ?? "missing_probe");
  const trigger = probe.guestAfterClick;
  const hasGuest = probe.expect.guest || probe.steps.some((s) => s.guest);
  if (
    !trigger && hasGuest &&
    await page.locator(mainSelector + " cf-iframe iframe").count() !== 1
  ) {
    return result("unverified", "guest_frame_not_unique");
  }
  const outcome = expected(page, held, probe.expect);
  const refusal = page.locator(refusalSelector).filter({ visible: true });
  let observation: Awaited<ReturnType<typeof observeGuest>> | undefined;
  let phase: "act" | "settle" | "guest" = "settle";
  let fromGuest = false;
  try {
    for (const step of probe.steps) {
      const final = completed === probe.steps.length - 1;
      if (trigger && await page.locator(mainSelector + " cf-iframe").count()) {
        return result("unverified", "guest_before_trigger");
      }
      if (final && !(trigger && probe.expect.guest) && await outcome.count()) {
        return result("unverified", "outcome_already_visible");
      }
      if (final && trigger) observation = await observeGuest(page);
      phase = "act";
      await act(page, held, step, fromGuest);
      phase = "settle";
      if (step.guest) fromGuest = true;
      completed++;
      if (page.url() !== item.url) {
        return result("unverified", "unexpected_navigation");
      }
      await settle(page);
      if (await refusal.count()) {
        return result("failed", await refusal.first().innerText());
      }
    }
    // An absent frame before the guest boots cannot prove it closed. Wait
    // for the observer to see a mounted frame detach or the host to finish.
    const hosts = page.locator(mainSelector + " cf-iframe");
    if (trigger || hasGuest) {
      phase = "guest";
      const visible = outcome.first().waitFor({ state: "visible" });
      if (trigger === "transient" && observation) {
        await Promise.race([observation.evaluate((o) => o.closed), visible]);
      } else {
        await visible;
      }
      phase = "settle";
      await settle(page);
    }
    if (observation) guestMount = await observation.evaluate((o) => o.read());
    if (await refusal.count()) {
      return result("failed", await refusal.first().innerText());
    }
    if (page.url() !== item.url) {
      return result("unverified", "unexpected_navigation");
    }
    if (guestMount && !guestMount.attached) {
      return result("unverified", "guest_mount_not_observed");
    }
    const matches = await outcome.count();
    if (!matches) return result("failed", "expected_outcome_missing");
    if (matches > 1) return result("unverified", "ambiguous_outcome");
    if (guestMount) {
      const { attached, loaded, detached } = guestMount;
      if (attached !== 1) return result("unverified", "guest_mount_not_unique");
      if (!loaded) return result("unverified", "guest_load_not_observed");
      const remaining = await hosts.count();
      if (trigger === "transient") {
        if (!detached || remaining) {
          return result("unverified", "guest_did_not_close");
        }
      } else {
        if (detached || remaining !== 1) {
          return result("unverified", "guest_did_not_stay_open");
        }
        const size = page.viewportSize()!;
        const metrics = await measureViewport(page, size.width, size.height);
        const failures: string[] = [];
        checkViewport(
          metrics,
          { ...item, expectGuest: true },
          "trigger",
          failures,
          [],
        );
        if (failures.length) return result("failed", failures[0]);
      }
    }
    return result("verified", "new_visible_outcome");
  } catch (err) {
    const message = err instanceof Error
      ? err.message.split("\n")[0]
      : String(err);
    if (page.isClosed()) return result("infra", message);
    if (observation) {
      guestMount = await observation.evaluate((o) => o.read()).catch(() =>
        undefined
      );
    }
    if (await refusal.count()) {
      return result("failed", await refusal.first().innerText());
    }
    if (
      phase === "guest" && err instanceof errors.TimeoutError &&
      guestMount?.attached === 0
    ) {
      return result("unverified", "guest_mount_not_observed");
    }
    if (err instanceof errors.TimeoutError || phase !== "act") {
      return result("infra", message);
    }
    return result("unverified", message);
  } finally {
    if (observation) {
      await observation.evaluate((o) => o.stop()).catch(() => {});
      await observation.dispose();
    }
  }
}
async function measureViewport(
  page: Page,
  width: number,
  height: number,
  visible?: string[] | null,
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
        mainText,
        // innerText can join a title button to the genre in the next
        // inline span. Keep visible button captions as separate text.
        captions: [
          ...(main?.querySelectorAll<HTMLElement>("button, cf-button") ?? []),
        ]
          .filter((el) =>
            el.checkVisibility({
              visibilityProperty: true,
              opacityProperty: true,
            })
          )
          .map((el) => el.innerText),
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
  for (const outer of page.mainFrame().childFrames()) {
    // A guest has no frames of its own, so a nested frame is the guest.
    const [frame = outer] = outer.childFrames();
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

  const { mainText, captions, ...metrics } = mainMetrics;
  const words = (text: string) =>
    " " + text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim() + " ";
  const content = [mainText, ...captions].map(words);
  return {
    viewport: { width, height },
    ...metrics,
    mainTextSample: mainText.slice(0, 240),
    missingText: visible?.filter((text) => {
      const needle = words(text);
      return !content.some((part) => part.includes(needle));
    }),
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
  held: boolean,
  item: SmokeItem,
  name: "desktop" | "mobile",
) {
  const size = name === "desktop"
    ? { width: 1280, height: 840 }
    : { width: 390, height: 844 };
  await page.setViewportSize(size);
  await settle(page);
  const guests = await page.locator(mainSelector + " cf-iframe").all();
  for (const guest of guests) {
    const outer = guest.locator("iframe");
    const inner = held ? outer.contentFrame().locator("iframe") : outer;
    const element = await inner.elementHandle();
    const frame = await element?.contentFrame();
    if (!frame) throw new Error("Guest frame detached while mounting");
    await frame.waitForLoadState();
    await frame.evaluate(async () => {
      await document.fonts.ready;
    });
  }
  // Loading a frame starts the guest channel. Let the host settle updates
  // from that load before taking the snapshot. A probe that depends on a
  // later guest response also waits for its own visible result.
  if (guests.length) await settle(page);
  const metrics = await measureViewport(
    page,
    size.width,
    size.height,
    item.visible,
  );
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
        const held = await servesHolder(page, manifest.serverOrigin);
        await page.goto(item.url, {
          waitUntil: "domcontentloaded",
        });
        const keyInput = page.locator("body > dialog.row-auth").getByLabel(
          "Identity key file",
          { exact: true },
        );
        await keyInput.setInputFiles(manifest.ownerKeyPath);
        await keyInput.waitFor({ state: "detached" });
        // The shell installs its settlement hook when it mounts cf-theme.
        // A refused subscription reports an error instead of mounting.
        await page.locator(mainSelector + " > cf-theme")
          .or(page.locator(refusalSelector).filter({ visible: true }))
          .first().waitFor({ state: "attached" });
        const desktop = await capture(page, held, item, "desktop");
        const mobile = await capture(page, held, item, "mobile");
        const opening = item.probe?.guestAfterClick
          ? { ...item, expectGuest: false }
          : item;
        checkViewport(desktop, opening, "desktop", errors, warnings);
        checkViewport(mobile, opening, "mobile", errors, warnings);
        if (
          item.probe?.guestAfterClick &&
          (desktop.cfIframeRects.length || mobile.cfIframeRects.length)
        ) {
          errors.push("guest_before_trigger");
        }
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
          interaction = await probeInteraction(page, held, item);
          if (
            interaction.completed &&
            interaction.reason !== "unexpected_navigation"
          ) {
            const target = scope(page, held, item.probe?.expect.guest);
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
    await browser.close();
  }
}

await main();
