/** Measures the page and dedicated worker together during Chrome verification. */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

/** Runs in both Chrome performance timelines. The worker fetches the core. */
export function httpResources() {
  return (performance.getEntriesByType(
    "resource",
  ) as PerformanceResourceTiming[])
    .filter((entry) => /^https?:/.test(entry.name))
    .map(({ name, transferSize }) => ({ name, transferSize }));
}

/** Counts every HTTP resource through takeover, including cache hits. */
export async function transfers(page: Page) {
  const workers = page.workers();
  expect(workers).toHaveLength(1);
  const resources = [
    ...await page.evaluate(httpResources),
    ...await workers[0].evaluate(httpResources),
  ];
  const navigation = await page.evaluate(() =>
    (performance.getEntriesByType(
      "navigation",
    )[0] as PerformanceNavigationTiming)
      .transferSize
  );
  expect(navigation).toBeGreaterThan(0);
  const total = resources.reduce(
    (sum, entry) => sum + entry.transferSize,
    navigation,
  );
  return { resources, total };
}
