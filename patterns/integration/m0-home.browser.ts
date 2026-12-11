/** Observe first Home navigation and an existing Home in separate browsers. */

import { toFileUrl } from "@std/path";

import { Identity } from "@commonfabric/identity";
import {
  Browser,
  env,
  type Page,
  type ProbeApi,
  waitForCondition,
} from "@commonfabric/integration";
import {
  disposePageRuntime,
  login,
  SHELL_VIEWPORT,
} from "@commonfabric/integration/shell-utils";
import {
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "@commonfabric/memory/v2/storage-path";
import {
  RemoteSessionFactory,
  storageAddressForHost,
} from "@commonfabric/runner/storage/v2";

import {
  clickCfButton,
  clickTrustedAction,
  fillCfInput,
  waitForSettledText,
  waitForText,
} from "./cfc-browser-helpers.ts";
import { observeMemoryRoute } from "./m0-browser-memory-route.ts";
import { startDelayProxy } from "./m0-delay-proxy.ts";

const profileName = "Ada Home Observer";
const spaceName = "Home Control Space";
const roundTripMs = 50;

type HomeObservation = { elapsedMs: number; navigationType: string };
type Posture = {
  gitSha: string | null;
  memoryUrl?: string;
  experimental?: { serverExecution?: boolean };
  cfc?: { enforcementMode?: { rung?: string } };
};

/** Find the actor's first usable create-space action, and any expected link. */
function observeHome(
  probe: ProbeApi,
  principal: string,
  expectedLink: string | null,
): HomeObservation | false {
  if (globalThis.app?.state().identity?.did() !== principal) return false;
  const creator = probe.collect("cf-space-create").find(probe.isRendered);
  const inputHost = creator?.shadowRoot?.querySelector("cf-message-input")
    ?.shadowRoot?.querySelector("cf-input");
  const input = inputHost?.shadowRoot?.querySelector("input");
  if (
    !input || !probe.isVisible(input) || input.disabled || input.readOnly ||
    !inputHost || probe.isDisabled(inputHost)
  ) return false;
  if (expectedLink !== null) {
    const link = probe.collect("cf-space-link").find((element) => {
      const chip = element.shadowRoot?.querySelector("cf-chip[interactive]");
      return !!chip && probe.isVisible(chip) && !probe.isDisabled(chip) &&
        probe.deepText(chip).trim() === expectedLink &&
        (element as Element & { spaceDid?: string }).spaceDid !== undefined;
    });
    if (!link) return false;
  }
  const navigation = performance.getEntriesByType("navigation")[0] as
    | PerformanceNavigationTiming
    | undefined;
  return navigation
    ? {
      elapsedMs: performance.now() - navigation.startTime,
      navigationType: navigation.type,
    }
    : false;
}

/** Open Home from an empty browser and record its DOM endpoint. */
async function withHome<Result>(
  proxy: URL,
  identity: Identity,
  expectedLink: string | null,
  observe: (page: Page, screen: HomeObservation) => Promise<Result>,
): Promise<Result> {
  const browser = await Browser.launch({ headless: env.HEADLESS });
  let page: Page | undefined;
  let route: Awaited<ReturnType<typeof observeMemoryRoute>> | undefined;
  try {
    page = await browser.newPage();
    await page.setViewportSize(SHELL_VIEWPORT);
    const memorySocket = storageAddressForHost(proxy);
    memorySocket.protocol = "ws:";
    route = await observeMemoryRoute(browser.wsEndpoint(), memorySocket);
    await page.goto(new URL("/", proxy).href);
    await page.applyConsoleFormatter();
    const [screen] = await Promise.all([
      waitForCondition(page, observeHome, {
        args: [identity.did(), expectedLink],
      }),
      login(page, identity),
    ]);
    if (!screen || !Number.isFinite(screen.elapsedMs) || screen.elapsedMs < 0) {
      throw new Error("Home observer did not return a navigation clock");
    }
    await route.verify();
    const result = await observe(page, screen);
    await route.verify();
    return result;
  } finally {
    try {
      if (page) await disposePageRuntime(page);
    } finally {
      route?.close();
      await browser.close();
    }
  }
}

/** Open the Home profile tab after the measured Spaces screen. */
async function showProfile(page: Page) {
  await clickCfButton(page, 'cf-tab[value="profile"]');
  await waitForText(page, "#home-profile-summary", profileName);
}

async function screenshotAfterTabAnimation(page: Page, path: string) {
  await page.evaluate(async () => {
    const roots: (Document | ShadowRoot)[] = [document];
    const animations = new Set<Animation>();
    for (const root of roots) {
      for (const animation of root.getAnimations()) {
        if (animation.effect?.getTiming().iterations !== Infinity) {
          animations.add(animation);
        }
      }
      for (const element of root.querySelectorAll("*")) {
        if (element.shadowRoot) roots.push(element.shadowRoot);
      }
    }
    await Promise.allSettled(
      [...animations].map((animation) => animation.finished),
    );
  });
  await page.screenshot(path);
}

/** Setup uses the trusted profile action and the UI's managed-space API. */
async function seedExistingHome(page: Page) {
  await clickCfButton(page, 'cf-tab[value="profile"]');
  await fillCfInput(page, "#wish-profile-picker-name-input", profileName);
  await clickTrustedAction(page, "CreateProfile");
  await waitForSettledText(page, "#home-profile-summary", profileName);
  await clickCfButton(page, 'cf-tab[value="spaces"]');
  await page.evaluate(async (name) => {
    const runtime = globalThis.commonfabric?.rt;
    if (!runtime) throw new Error("Home runtime is unavailable");
    await runtime.createSpace(name);
  }, { args: [spaceName] });
  await waitForSettledText(page, "cf-space-link", spaceName);
}

/** Check the Home's read grant independently with a synthetic nonmember. */
async function verifyHomeAcl(proxy: URL, identity: Identity) {
  const outsider = await Identity.generate({ implementation: "noble" });
  const factory = new RemoteSessionFactory(
    () => storageAddressForHost(proxy),
    outsider,
  );
  try {
    const refusal: unknown = await factory.create(identity.did()).then(
      async ({ client }) => {
        await client.close();
        return undefined;
      },
      (error: unknown) => error,
    );
    if (
      !(refusal instanceof Error) || refusal.name !== "AuthorizationError" ||
      !refusal.message.includes(`lacks READ on space ${identity.did()}`)
    ) {
      throw new Error("Expected the Home ACL to refuse an ungranted reader", {
        cause: refusal,
      });
    }
  } finally {
    await factory.close();
  }
}

/** Read the SQLite artifact created for the test principal. */
async function homeDatabaseBytes(store: URL, identity: Identity) {
  const file = await Deno.stat(resolveSpaceStoreUrl(store, identity.did()));
  if (!file.isFile || file.size === 0) {
    throw new Error("Expected a Home database on disk");
  }
  return file.size;
}

/** Confirm a fresh principal has no pre-existing SQLite Home. */
async function verifyNewIdentity(store: URL, identity: Identity) {
  try {
    await Deno.stat(resolveSpaceStoreUrl(store, identity.did()));
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return;
    throw error;
  }
  throw new Error("The new principal already has a Home database");
}

/** Require the disposable local Toolshed and its published browser proxy. */
async function localToolshed() {
  const memoryDir = Deno.env.get("CF_M0_MEMORY_DIR");
  if (!memoryDir?.startsWith("/")) {
    throw new Error("Set CF_M0_MEMORY_DIR to the disposable Toolshed store");
  }
  const upstream = new URL(env.API_URL);
  if (
    upstream.protocol !== "http:" ||
    !["localhost", "127.0.0.1", "[::1]"].includes(upstream.hostname)
  ) throw new Error("Use a disposable loopback Toolshed");
  const response = await fetch(new URL("api/meta", upstream));
  if (!response.ok) throw new Error(`Toolshed metadata: ${response.status}`);
  const meta: Posture = await response.json();
  const health = await fetch(new URL("api/health/stats", upstream));
  if (!health.ok) throw new Error(`Toolshed health: ${health.status}`);
  const { servingLoop } = await health.json();
  if (
    meta.experimental?.serverExecution !== true || !servingLoop ||
    meta.cfc?.enforcementMode?.rung !== "enforce-strict"
  ) throw new Error("Expected server execution and strict CFC");
  const published = meta.memoryUrl && new URL(meta.memoryUrl);
  if (
    !published || published.protocol !== "http:" ||
    published.hostname !== "127.0.0.1" || !published.port ||
    published.origin === upstream.origin
  ) throw new Error("Set MEMORY_PUBLIC_URL to an unused loopback proxy port");
  return {
    gitSha: meta.gitSha,
    upstream,
    port: Number(published.port),
    store: resolveMemoryEngineStoreRootUrl(toFileUrl(memoryDir), {
      singleFileMode: false,
    }),
  };
}

if (import.meta.main) {
  const scenario = Deno.args[0];
  if (
    (scenario !== "first-time" && scenario !== "existing") ||
    Deno.args.length !== 1
  ) throw new Error("Usage: m0-home.browser.ts first-time|existing");

  const { upstream, store, port, gitSha } = await localToolshed();
  const proxy = await startDelayProxy(upstream, roundTripMs, port);
  try {
    const identity = await Identity.generate({ implementation: "noble" });
    await verifyNewIdentity(store, identity);
    if (scenario === "existing") {
      await withHome(
        proxy.url,
        identity,
        null,
        (page) => seedExistingHome(page),
      );
      await homeDatabaseBytes(store, identity);
    }
    const sample = await withHome(
      proxy.url,
      identity,
      scenario === "existing" ? spaceName : null,
      async (page, screen) => {
        const prefix = Deno.env.get("CF_M0_PARITY_SCREENSHOT");
        if (prefix) {
          await screenshotAfterTabAnimation(page, `${prefix}-spaces.png`);
        }
        if (scenario === "existing") {
          await showProfile(page);
          if (prefix) {
            await screenshotAfterTabAnimation(page, `${prefix}-profile.png`);
          }
        }
        return screen;
      },
    );
    await verifyHomeAcl(proxy.url, identity);
    console.log(JSON.stringify({
      measurement: "m0-home-browser",
      scenario,
      gitSha,
      roundTripMs,
      browserMemoryRouteVerified: true,
      aclRefusalVerified: true,
      databaseBytes: await homeDatabaseBytes(store, identity),
      endpoint: scenario === "first-time"
        ? "Navigation to an enabled Home create-space input"
        : "Navigation to the Home Spaces tab with the seeded selectable space",
      ...(scenario === "existing"
        ? { profileVerifiedAfterEndpoint: profileName }
        : {}),
      sample,
      eligibleForControl: false,
      missingConditions: [
        "Authentication occurs during navigation",
        "Stable media has not been verified",
        "Unrelated history is held at one size",
        ...(scenario === "existing"
          ? [
            "The same server that seeded Home opens it again without a production park",
            "The profile and space appear in separate Home tabs",
          ]
          : []),
      ],
    }));
  } finally {
    await proxy.close();
  }
}
