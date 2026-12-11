/**
 * Observe a single cast and subsequent recasts in the real Lunch Poll.
 * A trusted click sets the start clock in the author's browser. Each page
 * records its own clock when the expected winner and tally are rendered.
 *
 * Run with deno run -A against a disposable source Toolshed serving the shell.
 * Set API_URL to its loopback URL and CF_M0_MEMORY_DIR to the local store
 * directory passed as MEMORY_DIR at startup. Start Toolshed with server
 * execution and ACL enforcement on. Set MEMORY_PUBLIC_URL to an unused
 * http://127.0.0.1 port. This script binds the delay proxy there for browsers'
 * memory traffic. CF_M0_LUNCH_SAMPLES sets the number of cast/recast pairs;
 * it defaults to one.
 */

import { join, toFileUrl } from "@std/path";

import { Identity } from "@commonfabric/identity";
import {
  Browser,
  createTestSpace,
  env,
  type Page,
  type ProbeApi,
  waitForCondition,
} from "@commonfabric/integration";
import {
  disposePageRuntime,
  login,
  SHELL_VIEWPORT,
  waitForShellReady,
} from "@commonfabric/integration/shell-utils";
import {
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "@commonfabric/memory/v2/storage-path";
import { appViewToUrlPath } from "@commonfabric/navigation";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
import {
  RemoteSessionFactory,
  storageAddressForHost,
} from "@commonfabric/runner/storage/v2";

import {
  clickCfButton,
  clickTrustedAction,
  fillCfInput,
  waitForActiveSpaceRoot,
  waitForRuntimeIdle,
  waitForSettledText,
} from "./cfc-browser-helpers.ts";
import { observeMemoryRoute } from "./m0-browser-memory-route.ts";
import { startDelayProxy } from "./m0-delay-proxy.ts";
import { initializePiecesController } from "./pieces-controller.ts";

const VOTERS = 10;
const VIEWERS = 3;
const TITLES = Array.from({ length: 10 }, (_, i) => `Place ${i + 1}`);
const AUTHOR = "Voter 1";
const RTT_MS = 50;
const ROUNDS = Number(Deno.env.get("CF_M0_LUNCH_SAMPLES") ?? 1);

function voteSelector(title: string, color: string): string {
  return `[data-option-title="${title}"] cf-button[data-vote="${color}"]`;
}

/** The live winner card and the vote that caused it must agree. */
function displayedWinner(
  probe: ProbeApi,
  title: string,
  color: string,
  summary: string,
  votedOption: string,
  author: string,
  observation: string,
): number | false {
  const page = globalThis as typeof globalThis & { m0WinnerObserver?: string };
  if (page.m0WinnerObserver !== observation) {
    page.m0WinnerObserver = observation;
    page.dispatchEvent(new Event("m0-winner-observer-ready"));
  }
  const label = probe.collect("span").find(
    (node) =>
      node.textContent?.trim() === "Top choice" && probe.isRendered(node),
  );
  const winner = label?.parentElement?.nextElementSibling;
  if (
    winner?.textContent?.trim() !== title ||
    winner.nextElementSibling?.textContent?.trim() !== summary
  ) {
    return false;
  }
  const swatch = probe.collect("[data-vote-swatch-name]").find((node) => {
    if (
      node.getAttribute("data-vote-swatch-name") !== author ||
      node.getAttribute("aria-label") !== `${author}: ${color} vote` ||
      !probe.isRendered(node)
    ) return false;
    for (let row = node.parentElement; row; row = row.parentElement) {
      if (row.firstElementChild?.textContent?.trim() === votedOption) {
        return true;
      }
    }
    return false;
  });
  return swatch ? performance.timeOrigin + performance.now() : false;
}

type GestureState = { at?: number; listener: (event: Event) => void };

async function sample(
  [author, second, third]: readonly [Page, Page, Page],
  color: "green" | "red",
) {
  await author.evaluate(
    (title, vote) => {
      const root = globalThis as typeof globalThis & {
        m0VoteGesture?: GestureState;
      };
      const gesture: GestureState = {
        listener(event) {
          const path = event.composedPath();
          if (
            !event.isTrusted ||
            !path.some((node) =>
              node instanceof Element &&
              node.getAttribute("data-option-title") === title
            ) ||
            !path.some((node) =>
              node instanceof Element &&
              node.getAttribute("data-vote") === vote
            )
          ) return;
          gesture.at = performance.timeOrigin + performance.now();
        },
      };
      root.m0VoteGesture = gesture;
      document.addEventListener("click", gesture.listener, { capture: true });
    },
    { args: [TITLES[0], color] },
  );
  try {
    const winner = color === "green" ? TITLES[0] : TITLES[1];
    const tally = color === "green" ? "10 love it" : "9 love it";
    const observation = crypto.randomUUID();
    const viewers = [author, second, third];
    const rendered = Promise.all(
      viewers.map((page) =>
        waitForCondition(page, displayedWinner, {
          args: [winner, color, tally, TITLES[0], AUTHOR, observation],
        })
      ),
    );
    const dispatch = async () => {
      await Promise.all(
        viewers.map((page) =>
          waitForCondition(page, (_probe, observation) => {
            const root = globalThis as typeof globalThis & {
              m0WinnerObserver?: string;
            };
            return root.m0WinnerObserver === observation;
          }, {
            args: [observation],
            events: ["m0-winner-observer-ready"],
          })
        ),
      );
      await clickCfButton(author, voteSelector(TITLES[0], color));
    };
    const [[local, remote, last]] = await Promise.all([rendered, dispatch()]);
    const start = await author.evaluate(() => {
      const root = globalThis as typeof globalThis & {
        m0VoteGesture?: GestureState;
      };
      return root.m0VoteGesture?.at ?? null;
    });
    if (
      start === null || typeof local !== "number" ||
      typeof remote !== "number" || typeof last !== "number" ||
      Math.min(local, remote, last) < start
    ) {
      throw new Error(
        `Invalid gesture or rendered timestamps for ${color}: ` +
          JSON.stringify({ start, local, remote, last }),
      );
    }
    return {
      winner,
      color,
      localFeedbackMs: local - start,
      secondViewerMs: remote - start,
      convergenceMs: Math.max(local, remote, last) - start,
    };
  } finally {
    await author.evaluate(() => {
      const root = globalThis as typeof globalThis & {
        m0VoteGesture?: GestureState;
      };
      if (root.m0VoteGesture) {
        document.removeEventListener(
          "click",
          root.m0VoteGesture.listener,
          true,
        );
        delete root.m0VoteGesture;
      }
    });
  }
}

function summary(raw: number[]) {
  const sorted = [...raw].sort((left, right) => left - right);
  const count = sorted.length;
  return {
    count,
    ...(count >= 30
      ? {
        medianMs: (sorted[Math.floor((count - 1) / 2)] +
          sorted[Math.floor(count / 2)]) / 2,
      }
      : {}),
    ...(count >= 300 ? { p95Ms: sorted[Math.ceil(0.95 * count) - 1] } : {}),
  };
}

if (!Number.isSafeInteger(ROUNDS) || ROUNDS < 1) {
  throw new Error("CF_M0_LUNCH_SAMPLES must be a positive integer");
}
const memoryDir = Deno.env.get("CF_M0_MEMORY_DIR");
if (!memoryDir?.startsWith("/")) {
  throw new Error("Set CF_M0_MEMORY_DIR to the disposable Toolshed store");
}
const upstream = new URL(env.API_URL);
if (
  upstream.protocol !== "http:" ||
  !["localhost", "127.0.0.1", "[::1]"].includes(upstream.hostname)
) {
  throw new Error("Use a disposable loopback Toolshed as API_URL");
}

const metaResponse = await fetch(new URL("api/meta", upstream));
if (!metaResponse.ok) {
  throw new Error(`Toolshed metadata: ${metaResponse.status}`);
}
const meta = await metaResponse.json();
const healthResponse = await fetch(new URL("api/health/stats", upstream));
if (!healthResponse.ok) {
  throw new Error(`Toolshed health: ${healthResponse.status}`);
}
const { servingLoop } = await healthResponse.json();
if (
  meta.experimental?.serverExecution !== true || !servingLoop ||
  meta.cfc?.enforcementMode?.rung !== "enforce-strict"
) {
  throw new Error("This control requires serving and strict CFC enforcement");
}

const browsers: Browser[] = [];
const pages: Page[] = [];
const routes: Awaited<ReturnType<typeof observeMemoryRoute>>[] = [];
const publishedMemory = meta.memoryUrl && new URL(meta.memoryUrl);
if (
  !publishedMemory || publishedMemory.protocol !== "http:" ||
  publishedMemory.hostname !== "127.0.0.1" || !publishedMemory.port ||
  publishedMemory.origin === upstream.origin
) {
  throw new Error(
    "Set Toolshed MEMORY_PUBLIC_URL to the proxy's free loopback port",
  );
}
const proxy = await startDelayProxy(
  upstream,
  RTT_MS,
  Number(publishedMemory.port),
);
try {
  const identities = await Promise.all(
    Array.from(
      { length: VOTERS },
      () => Identity.generate({ implementation: "noble" }),
    ),
  );
  const spaceDid = await createTestSpace(identities[0], {
    apiUrl: upstream,
    grants: Object.fromEntries(
      identities.slice(1).map((identity) => [identity.did(), "WRITE" as const]),
    ),
  });
  const outsider = await Identity.generate({ implementation: "noble" });
  const sessionFactory = new RemoteSessionFactory(
    () => storageAddressForHost(proxy.url),
    outsider,
  );
  try {
    const result = await sessionFactory.create(spaceDid).then(
      async ({ client }) => {
        await client.close();
        return "Unexpected admission";
      },
      (error) => String(error),
    );
    if (!result.includes(`lacks READ on space ${spaceDid}`)) {
      throw new Error(`Expected the outsider's ACL refusal, got: ${result}`);
    }
  } finally {
    await sessionFactory.close();
  }

  const controller = await initializePiecesController({
    apiUrl: upstream,
    identity: identities[0],
    space: spaceDid,
  });
  let pieceId: string;
  try {
    await controller.ensureDefaultPattern();
    const root = join(import.meta.dirname!, "..");
    const program = await resolveLocalProgram(
      (resolver) => controller.runtime.harness.resolve(resolver),
      { main: join(root, "apps", "lunch-poll", "main.tsx"), root },
    );
    pieceId = (await controller.create(program, { start: true })).id;
    await controller.runtime.idle();
    await controller.synced();
  } finally {
    await controller.dispose();
  }

  const storeRoot = resolveMemoryEngineStoreRootUrl(toFileUrl(memoryDir), {
    singleFileMode: false,
  });
  const db = await Deno.stat(resolveSpaceStoreUrl(storeRoot, spaceDid));
  if (!db.isFile || db.size === 0) {
    throw new Error("Expected a file-backed poll");
  }

  const url = new URL(appViewToUrlPath({ spaceDid, pieceId }), proxy.url).href;
  const memoryAddress = storageAddressForHost(proxy.url);
  memoryAddress.protocol = "ws:";
  for (let index = 0; index < identities.length; index++) {
    const browser = await Browser.launch({ headless: env.HEADLESS });
    browsers.push(browser);
    const page = await browser.newPage();
    pages.push(page);
    const route = await observeMemoryRoute(browser.wsEndpoint(), memoryAddress);
    routes.push(route);
    await page.setViewportSize(SHELL_VIEWPORT);
    await page.goto(url);
    await page.applyConsoleFormatter();
    await waitForShellReady(page);
    await login(page, identities[index]);
    await waitForActiveSpaceRoot(page, spaceDid);
    await route.verify();
    await waitForRuntimeIdle(page);
    await fillCfInput(page, "#wish-profile-name-input", `Voter ${index + 1}`);
    await clickTrustedAction(page, "CreateProfile");
    await waitForRuntimeIdle(page);
    await clickCfButton(page, "#lp-join-button");
    await waitForSettledText(page, "body", `${index + 1} joined`);

    if (index === 0) {
      for (const title of TITLES) {
        await page.evaluate(async (id, space, title) => {
          const piece = await globalThis.commonfabric.rt?.getPiece<{
            addOption: { title: string };
          }>(id, space);
          if (!piece) throw new Error("The author's poll is unavailable");
          await piece.cell().key("addOption").sendStrict(
            { title },
            { awaitHandling: true },
          );
        }, { args: [pieceId, spaceDid, title] });
        await waitForSettledText(page, "body", title);
      }
    } else {
      for (const title of TITLES.slice(0, 2)) {
        await clickCfButton(page, voteSelector(title, "green"));
      }
    }
    if (index >= VIEWERS) {
      await waitForCondition(
        pages[0],
        (probe, name) =>
          probe.collect("[data-vote-swatch-name]").filter((swatch) =>
            swatch.getAttribute("data-vote-swatch-name") === name &&
            swatch.getAttribute("aria-label") === `${name}: green vote`
          ).length === 2,
        { args: [`Voter ${index + 1}`] },
      );
      route.close();
      routes.pop();
      await disposePageRuntime(page);
      await browser.close();
      pages.pop();
      browsers.pop();
    }
    console.error(`Lunch Poll setup: voter ${index + 1}/${VOTERS}`);
  }

  const viewers = [pages[0], pages[1], pages[2]] as const;
  const baseline = () =>
    Promise.all(viewers.map((page) =>
      waitForCondition(page, (probe, count) => {
        return probe.collect("[data-vote-swatch-name]").length === count;
      }, { args: [2 * (VOTERS - 1)] })
    ));
  await baseline();
  const screenshot = Deno.env.get("CF_M0_PARITY_SCREENSHOT");
  if (screenshot) await viewers[0].screenshot(screenshot);
  const samples: (Awaited<ReturnType<typeof sample>> & {
    kind: "cast" | "recast";
  })[] = [];
  for (let round = 0; round < ROUNDS; round++) {
    samples.push({ kind: "cast", ...await sample(viewers, "green") });
    samples.push({ kind: "recast", ...await sample(viewers, "red") });
    if (round + 1 < ROUNDS) {
      // The present color's button clears the author's vote before the next cast.
      await clickCfButton(viewers[0], voteSelector(TITLES[0], "red"));
      await baseline();
    }
  }
  await Promise.all(routes.map((route) => route.verify()));
  const metrics = [
    "localFeedbackMs",
    "secondViewerMs",
    "convergenceMs",
  ] as const;
  const endpoints = Object.fromEntries(
    ["cast", "recast"].map((kind) => [
      kind,
      Object.fromEntries(
        metrics.map((metric) => [
          metric,
          summary(
            samples.filter((row) => row.kind === kind).map((row) =>
              row[metric]
            ),
          ),
        ]),
      ),
    ]),
  );
  console.log(JSON.stringify({
    measurement: "m0-lunch-poll-browser",
    gitSha: meta.gitSha,
    voters: VOTERS,
    options: TITLES.length,
    viewerBrowsers: new Set(browsers.map((browser) =>
      browser.wsEndpoint()
    )).size,
    roundTripMs: RTT_MS,
    browserMemoryWebSocket: memoryAddress.href,
    aclRefusalVerified: true,
    strictCfcVerified: true,
    databaseBytes: db.size,
    spaceDid,
    samples,
    endpoints,
    scenarioStart: "Authenticated viewers with the seeded poll already open",
    gestureWorkload: "One cast or recast per sample",
    eligibleForControl: false,
    missingConditions: [
      "Stable-media confirmation at the author has no verified endpoint",
      "Unrelated history is held at a single size",
      ...(ROUNDS < 30
        ? ["Fewer than 30 samples per gesture for a median"]
        : []),
      ...(ROUNDS < 300 ? ["Fewer than 300 samples per gesture for a p95"] : []),
    ],
  }));
} finally {
  for (const route of routes) route.close();
  await Promise.allSettled(pages.map(disposePageRuntime));
  await Promise.allSettled(browsers.map((browser) => browser.close()));
  await proxy.close();
}
