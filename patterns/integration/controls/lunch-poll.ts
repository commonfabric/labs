/** Drives Lunch Poll through its public profile, join, and voting gestures. */

import { maxOf } from "@commonfabric/collections/math";
import { Identity } from "@commonfabric/identity";
import { type Page, type ProbeApi } from "@commonfabric/integration";

import {
  clickCfButton,
  clickCfButtonsConcurrently,
  clickTrustedAction,
  fillCfInput,
  waitForRuntimeIdle,
  waitForSettledText,
} from "../cfc-browser-helpers.ts";
import { rendered, type Viewer } from "./browser.ts";
import { assertOverlap } from "./transport.ts";

const names = Array.from({ length: 10 }, (_, i) => `Voter ${i + 1}`);
const titles = names.map((_, i) => `Place ${i + 1}`);

function pollResult(
  probe: ProbeApi,
  winner: string,
  expected: readonly (readonly [string, string, string])[],
): boolean {
  const top = probe.collect("span").find((span) =>
    span.textContent?.trim() === "Top choice" && probe.isRendered(span)
  );
  if (
    top?.parentElement?.nextElementSibling?.textContent?.trim() !== winner
  ) return false;
  const swatches = probe.collect("[data-vote-swatch-name]").filter((swatch) =>
    probe.isRendered(swatch)
  );
  const options = new Set(expected.map(([title]) => title));
  const actual = new Set(swatches.map((swatch) => {
    let row = swatch.parentElement;
    while (
      row && !options.has(row.firstElementChild?.textContent?.trim() ?? "")
    ) {
      row = row.parentElement;
    }
    return JSON.stringify([
      row?.firstElementChild?.textContent?.trim(),
      swatch.getAttribute("data-vote-swatch-name"),
      swatch.getAttribute("aria-label"),
    ]);
  }));
  return swatches.length === expected.length &&
    actual.size === expected.length &&
    expected.every(([title, name, color]) =>
      actual.has(JSON.stringify([title, name, `${name}: ${color} vote`]))
    );
}

export function voters(): Promise<Identity[]> {
  return Promise.all(
    names.map(() => Identity.generate({ implementation: "noble" })),
  );
}

export async function createProfile(page: Page, name: string): Promise<void> {
  await fillCfInput(page, "#wish-profile-name-input", name);
  await clickTrustedAction(page, "CreateProfile");
  await waitForRuntimeIdle(page);
}

/** Sets up ten voters and ten options through the authored pattern. */
export async function seedPoll(viewers: Viewer[]): Promise<void> {
  const owner = viewers[0].page;
  for (const [index, viewer] of viewers.entries()) {
    await createProfile(viewer.page, names[index]);
    await clickCfButton(viewer.page, "#lp-join-button");
    await waitForSettledText(viewer.page, "body", `${index + 1} joined`);
  }
  for (const title of titles) {
    await fillCfInput(owner, "#lp-add-option-input", title);
    await clickCfButton(owner, "#lp-add-option-button");
    await Promise.all(
      viewers.map(({ page }) => waitForSettledText(page, "body", title)),
    );
  }
}

/** Times a cast or recast from the gesture to each viewer's asserted tally. */
export async function vote(
  viewers: Viewer[],
  colors: readonly string[],
  voterIndices: readonly number[],
  optionIndices: readonly number[],
  burst = false,
) {
  const expected = titles.flatMap((title, option) =>
    names.flatMap((name, voter) => {
      const color = colors[voter * titles.length + option];
      return color ? [[title, name, color] as const] : [];
    })
  );
  const score = titles.map((title) => ({
    title,
    red: expected.filter(([t, , c]) => t === title && c === "red").length,
    green: expected.filter(([t, , c]) => t === title && c === "green").length,
  }));
  score.sort((a, b) => a.red - b.red || b.green - a.green);

  const start = Promise.withResolvers<number>();
  for (const index of voterIndices) {
    viewers[index].page.setInteractionObserver({
      beforeClick: () => start.resolve(performance.now()),
    });
  }
  try {
    const targets = voterIndices.flatMap((voter) =>
      optionIndices.map((option) => ({
        page: viewers[voter].page,
        selector: `[data-option-title="${
          titles[option]
        }"] cf-button[data-vote="${colors[voter * titles.length + option]}"]`,
      }))
    );
    const [, observed] = await Promise.all([
      clickCfButtonsConcurrently(targets).catch((error: unknown) => {
        start.reject(error);
        throw error;
      }),
      start.promise.then(() =>
        Promise.all(
          viewers.map(({ page }) =>
            rendered(page, pollResult, score[0].title, expected)
          ),
        )
      ),
    ]);
    const startedAt = await start.promise;
    await Promise.all(viewers.map(({ page }) => waitForRuntimeIdle(page)));
    const each = await Promise.all(
      voterIndices.map((index) => viewers[index].wire.take(startedAt)),
    );
    const flights = each.flat();
    if (burst) {
      if (each.some((flights) => flights.length !== optionIndices.length)) {
        throw new Error(
          `Expected ${optionIndices.length} acknowledged event appends on each voting browser's transport`,
        );
      }
      assertOverlap(flights, targets.length);
    }
    return {
      localMs: observed[0] - startedAt,
      secondMs: observed[1] - startedAt,
      convergenceMs: maxOf(observed) - startedAt,
      acknowledgedEventAppends: flights.length,
    };
  } finally {
    for (const index of voterIndices) {
      viewers[index].page.setInteractionObserver(undefined);
    }
  }
}

export const allVoters = names.map((_, i) => i);
export const allOptions = titles.map((_, i) => i);
