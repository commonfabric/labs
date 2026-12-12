/** Measures the page and dedicated worker together during Chrome verification. */

import { expect } from "@std/expect";

import type { Page, WebSocket } from "playwright-core";

import {
  decodeClientMessage,
  decodeServerMessage,
} from "../src/protocol/mod.ts";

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

/** Waits for the receipt of the event sent by one gesture. */
export async function commitGesture(
  socket: WebSocket,
  act: () => Promise<void>,
) {
  let id: string | undefined;
  const sent = socket.waitForEvent("framesent", ({ payload }) => {
    if (typeof payload === "string") return false;
    const message = decodeClientMessage(new Uint8Array(payload));
    if (message.kind !== "event") return false;
    id = message.clientEventId;
    return true;
  });
  const committed = socket.waitForEvent("framereceived", ({ payload }) => {
    if (!id || typeof payload === "string") return false;
    const message = decodeServerMessage(new Uint8Array(payload));
    return message.kind === "frame" &&
      message.outcomes.some((outcome) =>
        outcome.clientEventId === id && outcome.kind === "committed"
      );
  });
  await Promise.all([sent, committed, act()]);
}
