/** Provides real browser processes with independent storage connections. */

import type { Identity } from "@commonfabric/identity";
import {
  Browser,
  type Page,
  type ProbeApi,
  readWithProbe,
  waitForCondition,
} from "@commonfabric/integration";
import {
  login,
  SHELL_VIEWPORT,
  waitForShellReady,
} from "@commonfabric/integration/shell-utils";
import {
  type AppView,
  appViewToUrlPath,
  NAVIGATE_EVENT,
} from "@commonfabric/navigation";

import { waitForRuntimeIdle } from "../cfc-browser-helpers.ts";
import { tap } from "./transport.ts";

export interface Viewer {
  readonly browser: Browser;
  readonly page: Page;
  readonly wire: ReturnType<typeof tap>;
}

/** A separate launch and profile per viewer, with cleanup after partial setup. */
export async function withViewers<T>(
  upstream: URL,
  identities: readonly Identity[],
  initial: AppView,
  run: (viewers: Viewer[]) => Promise<T>,
): Promise<T> {
  const viewers: Viewer[] = [];
  const resources: (() => Promise<void>)[] = [];
  try {
    for (const identity of identities) {
      const wire = tap(upstream);
      resources.push(() => wire.close());
      const browser = await Browser.launch({ headless: true });
      resources.push(() => browser.close());
      const page = await browser.newPage();
      viewers.push({ browser, page, wire });
      await page.setViewportSize(SHELL_VIEWPORT);
      await page.goto(new URL(appViewToUrlPath(initial), wire.url).href);
      await waitForShellReady(page);
      await login(page, identity);
      await waitForRuntimeIdle(page);
    }
    if (
      new Set(viewers.map(({ browser }) => browser.wsEndpoint())).size !==
        identities.length
    ) {
      throw new Error("Viewers do not have distinct Chrome processes");
    }
    return await run(viewers);
  } finally {
    for (const dispose of resources.reverse()) {
      await dispose().catch((error: unknown) => console.error(error));
    }
  }
}

/** Navigates in the existing shell document and keeps its runtime available. */
export function navigate(viewer: Viewer, view: AppView): Promise<void> {
  return viewer.page.evaluate((type, detail) => {
    globalThis.dispatchEvent(new CustomEvent(type, { detail }));
  }, { args: [NAVIGATE_EVENT, view] });
}

/** Waits for rendered content and one opportunity to paint it. */
export async function rendered<Args extends readonly unknown[]>(
  page: Page,
  predicate: (probe: ProbeApi, ...args: Args) => boolean,
  ...args: Args
): Promise<number> {
  await waitForCondition(page, predicate, { args });
  await page.evaluate(() =>
    new Promise<void>((resolve) => {
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    })
  );
  const painted = performance.now();
  if (!await readWithProbe(page, predicate, { args })) {
    throw new Error("The rendered result disappeared before paint");
  }
  return painted;
}

/** Wraps one dispatched gesture and independently running presentation observers. */
export async function gesture<T>(
  authors: readonly Page[],
  dispatch: () => Promise<void>,
  observe: (started: Promise<number>) => Promise<T>,
): Promise<{ start: number; result: T }> {
  const start = Promise.withResolvers<number>();
  for (const author of authors) {
    author.setInteractionObserver({
      beforeClick: () => start.resolve(performance.now()),
    });
  }
  try {
    const [result] = await Promise.all([
      observe(start.promise),
      dispatch().catch((error: unknown) => {
        start.reject(error);
        throw error;
      }),
    ]);
    return { start: await start.promise, result };
  } finally {
    for (const author of authors) author.setInteractionObserver(undefined);
  }
}
