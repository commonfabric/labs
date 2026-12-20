/** Browser gestures and independent display assertions for Home, chat, and Topics. */

import { fromFileUrl } from "@std/path";

import { maxOf } from "@commonfabric/collections/math";
import type { DID, Identity } from "@commonfabric/identity";
import type { ProbeApi } from "@commonfabric/integration";
import {
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "@commonfabric/memory/v2/storage-path";
import type { AppView } from "@commonfabric/navigation";

import {
  clickCfButton,
  clickTrustedAction,
  fillCfInput,
  waitForRuntimeIdle,
} from "../cfc-browser-helpers.ts";
import { openSpaceFiles } from "../multi-runtime-harness.ts";
import { gesture, navigate, rendered, type Viewer } from "./browser.ts";
import { createProfile } from "./lunch-poll.ts";
import { assertOverlap } from "./transport.ts";

export interface Deployment {
  pid: number;
  memoryRoot: URL;
}

export async function checkParked(host: Deployment, space: DID): Promise<void> {
  const path = await Deno.realPath(fromFileUrl(resolveSpaceStoreUrl(
    resolveMemoryEngineStoreRootUrl(host.memoryRoot, { singleFileMode: false }),
    space,
  )));
  if ((await openSpaceFiles(path, host.pid)).length) {
    throw new Error(
      "The server already holds the target space's SQLite file open",
    );
  }
}

export async function createHome(
  viewer: Viewer,
  identity: Identity,
  host: Deployment,
): Promise<{ elapsedMs: number; databaseExistedBeforeNavigation: boolean }> {
  const homeFile = resolveSpaceStoreUrl(
    resolveMemoryEngineStoreRootUrl(host.memoryRoot, { singleFileMode: false }),
    identity.did(),
  );
  let databaseExistedBeforeNavigation = true;
  try {
    if (!(await Deno.stat(homeFile)).isFile) {
      throw new Error("Expected a file at Home's SQLite database path");
    }
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
    databaseExistedBeforeNavigation = false;
  }
  const start = performance.now();
  await navigate(viewer, { builtin: "home" });
  await rendered(viewer.page, (probe) => {
    const tab = probe.collect('cf-tab[value="profile"]')[0];
    return !!tab && probe.isRendered(tab) && !tab.hasAttribute("disabled");
  });
  if (!(await Deno.stat(homeFile)).isFile) {
    throw new Error("Expected Home's SQLite database after navigation");
  }
  await waitForRuntimeIdle(viewer.page);
  await clickCfButton(viewer.page, 'cf-tab[value="profile"]');
  const displayed = await rendered(
    viewer.page,
    (probe) =>
      probe.collect("#wish-profile-picker-name-input").some(probe.isRendered),
  );
  return { elapsedMs: displayed - start, databaseExistedBeforeNavigation };
}

/** The cold Home endpoint includes the stored profile and a selectable room. */
export async function openHome(
  viewer: Viewer,
  owner: DID,
  host: Deployment,
  expectedProfile: string,
  expectedRoom: string,
): Promise<number> {
  await checkParked(host, owner);
  const start = performance.now();
  await navigate(viewer, { builtin: "home" });
  const displayed = await rendered(
    viewer.page,
    (probe, profile, room) => {
      const shownProfile = probe.collect("cf-profile-badge").some((badge) =>
        probe.isRendered(badge) && probe.deepText(badge).includes(profile)
      );
      const selectableRoom = probe.collect("cf-space-link").some((element) =>
        probe.isRendered(element) && !element.hasAttribute("disabled") &&
        probe.deepText(element).trim() === room
      );
      return shownProfile && selectableRoom;
    },
    expectedProfile,
    expectedRoom,
  );
  return displayed - start;
}

function chatResult(
  probe: ProbeApi,
  messages: readonly string[],
  author: string,
): boolean {
  const composer = probe.collect("#fabrichat-message")[0];
  if (
    !composer || !probe.isRendered(composer) ||
    composer.hasAttribute("disabled")
  ) return false;
  const rows = probe.collect("#fabrichat-messages cf-cfc-authorship").filter((
    row,
  ) => probe.isRendered(row));
  let previous = -1;
  return messages.every((expected) => {
    const index = rows.findIndex((row) => {
      const text = probe.deepText(row);
      return text.includes(expected) && "authorshipState" in row &&
        row.authorshipState === "verified";
    });
    if (index <= previous) return false;
    previous = index;
    return true;
  }) && probe.collect("#fabrichat-messages").some((list) =>
    probe.isRendered(list) && probe.deepText(list).includes(author)
  );
}

export async function seedChat(
  viewer: Viewer,
  messageCount: number,
  prefix: string,
  author: string,
): Promise<string[]> {
  await createProfile(viewer.page, author);
  const messages: string[] = [];
  for (let i = 0; i < messageCount; i++) {
    const body = `${prefix} message ${i.toString().padStart(4, "0")}`;
    await fillCfInput(viewer.page, "#fabrichat-message", body);
    await clickTrustedAction(viewer.page, "ChatSend");
    await rendered(viewer.page, chatResult, [body], author);
    messages.push(body);
  }
  return messages;
}

export async function openChat(
  viewer: Viewer,
  view: AppView & { spaceDid: DID },
  host: Deployment,
  latest: string[],
  author: string,
): Promise<number> {
  await checkParked(host, view.spaceDid);
  const start = performance.now();
  await navigate(viewer, view);
  return await rendered(viewer.page, chatResult, latest, author) - start;
}

export async function sendChat(
  viewers: Viewer[],
  body: string,
  author: string,
): Promise<number[]> {
  const [sender] = viewers;
  await fillCfInput(sender.page, "#fabrichat-message", body);
  const { start, result } = await gesture(
    [sender.page],
    () => clickTrustedAction(sender.page, "ChatSend"),
    async (started) => {
      await started;
      return await Promise.all(
        viewers.map(({ page }) => rendered(page, chatResult, [body], author)),
      );
    },
  );
  await waitForRuntimeIdle(sender.page);
  if ((await sender.wire.take(start)).length !== 1) {
    throw new Error("The transport did not observe the message's event append");
  }
  return result.map((end) => end - start);
}

function topicResult(
  probe: ProbeApi,
  titles: string[],
): boolean {
  const cards = probe.collect("cf-card").filter((element) =>
    probe.isRendered(element)
  );
  return titles.every((title) =>
    cards.some((element) =>
      element.querySelector("cf-text")?.textContent?.trim() === title &&
      !!element.querySelector("cf-cell-link")
    )
  );
}

/** Dispatches two creates from separate viewers and proves transport overlap. */
export async function createTopics(
  viewers: Viewer[],
  titles: [string, string],
): Promise<number> {
  const field = 'cf-input[placeholder="What deserves shared attention?"]';
  const create = 'cf-field[label="New topic"] + cf-button';
  await Promise.all(
    titles.map((title, i) => fillCfInput(viewers[i].page, field, title)),
  );
  const { start, result } = await gesture(
    viewers.slice(0, 2).map(({ page }) => page),
    async () => {
      await Promise.all(
        viewers.slice(0, 2).map(({ page }) => clickCfButton(page, create)),
      );
    },
    async (started) => {
      await started;
      return await Promise.all(
        viewers.map(({ page }) => rendered(page, topicResult, titles)),
      );
    },
  );
  await Promise.all(viewers.map(({ page }) => waitForRuntimeIdle(page)));
  const each = await Promise.all(
    viewers.slice(0, 2).map(({ wire }) => wire.take(start)),
  );
  if (each.some((flights) => flights.length !== 1)) {
    throw new Error("The transport did not observe one event append per topic");
  }
  assertOverlap(each.flat(), 2);
  return maxOf(result) - start;
}

export async function loadTopics(
  viewer: Viewer,
  view: AppView & { spaceDid: DID },
  host: Deployment,
  titles: string[],
): Promise<number> {
  await checkParked(host, view.spaceDid);
  const start = performance.now();
  await navigate(viewer, view);
  return await rendered(viewer.page, topicResult, titles) - start;
}
