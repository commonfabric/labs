/** Observe real Topics board loads and filings in a disposable source Toolshed. */

import { toFileUrl } from "@std/path";

import { maxOf } from "@commonfabric/collections/math";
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
  waitForShellReady,
} from "@commonfabric/integration/shell-utils";
import {
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "@commonfabric/memory/v2/storage-path";
import { type AppView, appViewToUrlPath } from "@commonfabric/navigation";
import {
  RemoteSessionFactory,
  storageAddressForHost,
} from "@commonfabric/runner/storage/v2";

import {
  clickCfButtonsConcurrently,
  clickTrustedAction,
  fillCfInput,
  waitForActiveSpaceRoot,
  waitForRuntimeIdle,
} from "./cfc-browser-helpers.ts";
import { observeMemoryRoute } from "./m0-browser-memory-route.ts";
import { startDelayProxy } from "./m0-delay-proxy.ts";
import { initializePiecesController } from "./pieces-controller.ts";
import { seedTopicBoard, topicIndexActivity } from "./topic-board-fixture.ts";
import { CARD_PAGE, waitForBoardCards } from "./topic-board-session.ts";

const titleInput = 'cf-vstack[slot="footer"] cf-input';
const startButton = 'cf-vstack[slot="footer"] cf-button';

type Route = Awaited<ReturnType<typeof observeMemoryRoute>>;
type Viewer = { browser: Browser; page: Page; route: Route };

async function openViewer(
  identity: Identity,
  view: AppView,
  proxyUrl: URL,
  memoryAddress: URL,
  viewers: Viewer[],
) {
  const browser = await Browser.launch({ headless: true });
  try {
    const page = await browser.newPage();
    const route = await observeMemoryRoute(browser.wsEndpoint(), memoryAddress);
    viewers.push({ browser, page, route });
    await page.setViewportSize(SHELL_VIEWPORT);
    const home = appViewToUrlPath({ spaceDid: identity.did() });
    await page.goto(new URL(home, proxyUrl).href);
    await page.applyConsoleFormatter();
    await waitForShellReady(page);
    await login(page, identity);
    await waitForRuntimeIdle(page);
    await route.verify();
    const start = performance.now();
    await page.evaluate((target) => globalThis.app.setView(target), {
      args: [view],
    });
    return { page, start };
  } catch (error) {
    if (!viewers.some((viewer) => viewer.browser === browser)) {
      await browser.close();
    }
    throw error;
  }
}

function visibleFilings(
  probe: ProbeApi,
  titles: readonly string[],
  expectedCount: number,
  token: string,
) {
  const state = globalThis as typeof globalThis & { m0TopicsObserver?: string };
  if (state.m0TopicsObserver !== token) {
    state.m0TopicsObserver = token;
    state.dispatchEvent(new Event("m0-topics-observer"));
  }
  const cards = probe.collect("cf-card").filter((card) =>
    probe.isRendered(card)
  );
  if (
    cards.length !== 50 ||
    !probe.collect("cf-text").some((text) =>
      probe.isRendered(text) &&
      probe.deepText(text).trim().startsWith(`${expectedCount} topics`)
    )
  ) return false;
  const numbers = titles.map((title) => {
    const card = cards.find((card) => probe.deepText(card).includes(title));
    return card?.querySelector("[data-member-name]")?.textContent?.trim() ?? "";
  });
  const expected = [String(expectedCount - 1), String(expectedCount)];
  if (!expected.every((number) => numbers.includes(number))) return false;
  return { time: performance.timeOrigin + performance.now(), numbers };
}

async function armGesture(page: Page) {
  await page.evaluate((selector) => {
    const state = globalThis as typeof globalThis & {
      m0TopicsGesture?: number;
    };
    const capture = (event: Event) => {
      if (
        event.isTrusted &&
        event.composedPath().some((node) =>
          node instanceof Element && node.matches(selector)
        )
      ) {
        state.m0TopicsGesture = performance.timeOrigin + performance.now();
        document.removeEventListener("click", capture, true);
      }
    };
    document.addEventListener("click", capture, true);
  }, { args: [startButton] });
}

async function observeFilings(
  pages: readonly Page[],
  titles: readonly string[],
  count: number,
) {
  const authors = pages.slice(0, 2);
  await Promise.all(authors.map(armGesture));
  const token = crypto.randomUUID();
  const observed = Promise.all(
    pages.map((page) =>
      waitForCondition(page, visibleFilings, { args: [titles, count, token] })
    ),
  );
  const dispatch = async () => {
    await Promise.all(
      pages.map((page) =>
        waitForCondition(page, (_probe, expected) => {
          const state = globalThis as typeof globalThis & {
            m0TopicsObserver?: string;
          };
          return state.m0TopicsObserver === expected;
        }, { args: [token], events: ["m0-topics-observer"] })
      ),
    );
    await clickCfButtonsConcurrently(authors.map((page) => ({
      page,
      selector: startButton,
    })));
  };
  const [screens] = await Promise.all([observed, dispatch()]);
  const starts = await Promise.all(
    authors.map((page) =>
      page.evaluate(() =>
        (globalThis as typeof globalThis & { m0TopicsGesture?: number })
          .m0TopicsGesture
      )
    ),
  );
  const [left, right] = starts;
  if (left === undefined || right === undefined) {
    throw new Error(
      "Topics filing did not capture both trusted Start gestures",
    );
  }
  const start = Math.min(left, right);
  const lastGesture = Math.max(left, right);
  const results = screens.map((screen) => {
    if (screen === undefined || screen.time < lastGesture) {
      throw new Error("Topics filing rendered before both expected gestures");
    }
    return { ms: screen.time - start, numbers: screen.numbers };
  });
  const [first] = results;
  if (
    first === undefined ||
    results.some(({ numbers }) =>
      numbers.some((number, index) => number !== first.numbers[index])
    )
  ) {
    throw new Error(
      "Topics viewers disagree about which number each title received",
    );
  }
  return {
    batchMs: maxOf(results.map(({ ms }) => ms)),
    screenMs: results.map(({ ms }) => ms),
    gestureSkewMs: lastGesture - start,
    numbersByTitle: Object.fromEntries(titles.map((title, index) => [
      title,
      first.numbers[index],
    ])),
  };
}

async function run() {
  const topics = Number(Deno.env.get("CF_M0_TOPICS_COUNT") ?? "100");
  const scratch = Deno.env.get("CF_M0_MEMORY_DIR");
  if (![100, 1_000, 10_000].includes(topics) || !scratch?.startsWith("/")) {
    throw new Error(
      "Set a disposable CF_M0_MEMORY_DIR and a Topics scale of 100, 1000, or 10000",
    );
  }
  const upstream = new URL(env.API_URL);
  if (
    upstream.protocol !== "http:" ||
    !["127.0.0.1", "localhost", "[::1]"].includes(upstream.hostname)
  ) throw new Error("API_URL must be a disposable loopback Toolshed");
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
  ) throw new Error("This control requires server execution and strict CFC");
  const published = new URL(meta.memoryUrl);
  if (
    published.protocol !== "http:" || published.hostname !== "127.0.0.1" ||
    !published.port
  ) {
    throw new Error(
      "Set MEMORY_PUBLIC_URL to the delay proxy's free loopback port",
    );
  }
  if (published.port === upstream.port) {
    throw new Error("The proxy needs its own port");
  }
  const proxy = await startDelayProxy(upstream, 50, Number(published.port));
  const viewers: Viewer[] = [];
  let stage = "seed";
  try {
    const [owner, writer, reader, outsider] = await Promise.all(
      Array.from(
        { length: 4 },
        () => Identity.generate({ implementation: "noble" }),
      ),
    );
    const fixture = await seedTopicBoard({
      apiUrl: upstream,
      identity: owner,
      grants: { [writer.did()]: "WRITE", [reader.did()]: "READ" },
      topicCount: topics,
      crossrefsPerTopic: 1,
      citingTopics: 1,
      onTopic: (index) => {
        if ((index + 1) % 10 === 0) {
          console.error(`Topics seed: ${index + 1}/${topics}`);
        }
      },
    });
    if (
      fixture.topics.length !== topics ||
      new Set(fixture.topics.map((row) => row.fid)).size !== topics
    ) {
      throw new Error(
        "The real Topics addTopic receipts do not identify the expected set of pieces",
      );
    }
    stage = "seed index readback";
    const controller = await initializePiecesController({
      apiUrl: upstream,
      identity: owner,
      space: fixture.spaceDid,
    });
    try {
      const board = await controller.get(fixture.boardId);
      const activity = await topicIndexActivity(
        board,
        fixture.topics.map(({ title }) => title),
      );
      for (const [index, topic] of fixture.topics.entries()) {
        topic.lastActivityAt = activity[index];
      }
    } finally {
      await controller.dispose();
    }
    const storeRoot = resolveMemoryEngineStoreRootUrl(toFileUrl(scratch), {
      singleFileMode: false,
    });
    const db = await Deno.stat(
      resolveSpaceStoreUrl(storeRoot, fixture.spaceDid),
    );
    if (!db.isFile || db.size === 0) {
      throw new Error("Expected a file-backed board");
    }

    stage = "outsider admission";
    const outsiderSessions = new RemoteSessionFactory(
      () => storageAddressForHost(proxy.url),
      outsider,
    );
    try {
      const result = await outsiderSessions.create(fixture.spaceDid).then(
        async ({ client }) => {
          await client.close();
          return undefined;
        },
        (error: unknown) => error,
      );
      if (
        !(result instanceof Error) || result.name !== "AuthorizationError" ||
        !result.message.includes(`lacks READ on space ${fixture.spaceDid}`)
      ) {
        throw new Error(`Expected the outsider's ACL refusal, got ${result}`);
      }
    } finally {
      await outsiderSessions.close();
    }

    const board = { spaceDid: fixture.spaceDid, pieceId: fixture.boardId };
    const memoryAddress = storageAddressForHost(proxy.url);
    memoryAddress.protocol = "ws:";
    stage = "board render";
    const loaded = [];
    for (const identity of [owner, writer, reader]) {
      const { page, start } = await openViewer(
        identity,
        board,
        proxy.url,
        memoryAddress,
        viewers,
      );
      const cards = await waitForBoardCards(page, fixture, CARD_PAGE, {
        more: true,
        fewer: false,
      });
      if (new Set(cards).size !== CARD_PAGE) {
        throw new Error("The Topics window repeats a card");
      }
      loaded.push({ page, ms: performance.now() - start, cards });
    }
    console.error(
      `Topics board: ${CARD_PAGE} distinct rendered cards per browser`,
    );

    stage = "file from two browsers";
    const filings = ["M0 filing from the owner", "M0 filing from the writer"];
    for (const [index, { page }] of loaded.slice(0, 2).entries()) {
      await waitForActiveSpaceRoot(page, fixture.spaceDid);
      await fillCfInput(
        page,
        "#wish-profile-name-input",
        `M0 Topics user ${index + 1}`,
      );
      await clickTrustedAction(page, "CreateProfile");
      await waitForRuntimeIdle(page);
      await fillCfInput(page, titleInput, filings[index]);
      console.error(`Topics filing: draft armed in browser ${index + 1}`);
    }
    const filing = await observeFilings(
      loaded.map(({ page }) => page),
      filings,
      topics + 2,
    );
    for (const view of viewers) await view.route.verify();
    const distinctBrowsers = new Set(viewers.map(({ browser }) =>
      browser.wsEndpoint()
    )).size;
    if (distinctBrowsers !== 3) {
      throw new Error("Expected three distinct browser processes");
    }
    console.log(JSON.stringify({
      measurement: "m0-topics-browser",
      validation: "partial",
      eligibleForControl: false,
      gitSha: meta.gitSha,
      seededTopicsVerifiedInIndex: fixture.topics.length,
      viewers: distinctBrowsers,
      roundTripMs: 50,
      databaseBytes: db.size,
      board: {
        endpoint:
          "authenticated shell route request through the first rendered card window",
        samplesMs: loaded.map(({ ms }) => ms),
        cardCounts: loaded.map(({ cards }) => cards.length),
      },
      filing: {
        endpoint:
          "first trusted Start click to both titles, filing numbers and new count on all three screens",
        ...filing,
        titles: filings,
      },
      missingConditions: [
        "production parked store and external cold-state evidence",
        "private backlink with the same board and different viewer clearance",
        "transport timestamps proving both filings were in flight together",
        "stable-media confirmation",
      ],
    }));
  } catch (error) {
    throw new Error(`Topics control failed at ${stage}`, { cause: error });
  } finally {
    try {
      await Promise.allSettled(viewers.map(async ({ browser, page, route }) => {
        route.close();
        try {
          await disposePageRuntime(page);
        } finally {
          await browser.close();
        }
      }));
    } finally {
      await proxy.close();
    }
  }
}

if (import.meta.main) await run();
