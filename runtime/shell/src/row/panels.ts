/** Routes canonical locations to the authenticated directory and space views. */

import {
  describeSettled,
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  DirectoryBusy,
  interfaceView,
  newSpace,
  resolveSettled,
  type RowDriver,
  type RowSession,
  RowUnavailable,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import type { ViewSubscription } from "@commonfabric/client";
import { parseAddressStrict } from "@commonfabric/client/address";
import {
  type Described,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
  viewRefusalMessage,
} from "@commonfabric/client/protocol";

import { action, element } from "./controls.ts";
import {
  HistoryScrubberController,
  mountHistoryScrubber,
} from "./history-scrubber.ts";
import { acceptRowOffer, joinRowSpace, leaveRowSpace } from "./leave.ts";
import { type RowLocation, rowLocation } from "./location.ts";
import { committed, membersPanel } from "./members.ts";
import {
  type Connect,
  directoryFor,
  localSpace,
  membershipTarget,
  rootTitle,
} from "./membership.ts";
import { shellStyles, spaceNavigation } from "./navigation.ts";
import {
  type Mount,
  mountWithHistory,
  previewExport,
  projectionFor,
} from "./pattern-history.ts";
import { proposalsPanel } from "./proposals.ts";
import { endDismissal, resumeInterrupted } from "./space-act.ts";
import { SAY_SO_MS } from "./waiting.ts";

export { type Connect, directoryFor, localSpace } from "./membership.ts";

/** Displays released exports and upgrades by saving an earlier source against the current head. */
function inspect(
  panel: HTMLElement,
  driver: RowDriver,
  description: Described,
) {
  panel.append(element("h2", "Inspector"), element("p", description.planHash));
  for (const item of description.exports) {
    const line = element("details");
    line.append(
      element("summary", item.kind + " · " + item.name),
      element("pre", JSON.stringify(item, null, 2)),
    );
    panel.append(line);
  }
  action(panel, "Show source history", async () => {
    const { result } = await driver.source(description.planHash);
    if (result.kind !== "found") throw new Error("Source unavailable");
    panel.append(
      element(
        "pre",
        new TextDecoder().decode(result.modules.get(result.entry)),
      ),
    );
    for (const version of result.history ?? []) {
      if (version.planHash === description.planHash) continue;
      action(panel, "Restore source " + version.planHash, async () => {
        const old = (await driver.source(version.planHash)).result;
        if (old.kind !== "found" || old.bundleHash !== version.bundleHash) {
          throw new Error("Source unavailable");
        }
        const saved = await driver.save(
          { entry: old.entry, modules: old.modules, lock: result.lock },
          "update",
          description.planHash,
        );
        if (
          saved.result.kind !== "accepted" ||
          saved.result.outcome.kind !== "committed"
        ) throw new Error("Upgrade refused");
        location.reload();
      });
    }
  });
}

/** Offers to instantiate an installed lineage only to owners of an empty space. */
export async function empty(
  panel: HTMLElement,
  driver: Pick<RowDriver, "call" | "describe" | "read">,
  instance: string,
) {
  panel.append(
    element("h2", "This space has no root instance"),
    element(
      "p",
      "Open an instance directly using its address.",
    ),
  );
  const api = await driver.describe(instance);
  if (!api.exports.some((e) => e.name === "lineages")) return;
  const space = await driver.read(2, { instance }, api);
  const metadata = space.edits.find((edit) => edit.kind === "update");
  const root = metadata?.fields.get(2)?.value;
  if (root?.kind !== "bytes") return;
  const rows = await driver.read(8, { instance }, api);
  for (const edit of rows.edits) {
    if (edit.kind !== "update") continue;
    const lineage = edit.fields.get(1)?.value;
    if (
      lineage?.kind !== "bytes" || lineage.value.toHex() !== root.value.toHex()
    ) continue;
    action(panel, "Set root " + lineage.value.toHex(), async () => {
      const args = spaceArguments(
        new Map<number, ResultValue>([
          [1, lineage],
          [2, { kind: "record", fields: new Map() }],
          [3, { kind: "bool", value: true }],
        ]),
      );
      committed(await driver.call(spaceVerbs.instantiate, args, { instance }));
      location.reload();
    });
  }
}

/** Persona switching and creation callbacks supplied by the shell entry. */
export interface IdentityControls {
  listPersonas(): Promise<
    {
      principal: string;
      label: string;
      profileAddress: string;
    }[]
  >;
  switchIdentity(principal?: string): Promise<void>;
  createPersona(): Promise<void>;
}

/**
 * Mounts one cross-space view inline inside a host container. It calls
 * `onWithdrawn` when it has removed a view that can no longer be shown.
 */
export type MountInline = (
  root: HTMLElement,
  sub: ViewSubscription,
  address: string,
  onWithdrawn: () => void,
) => Promise<(() => Promise<void>) | undefined>;

/**
 * Watches `.cf-inline-space[aria-label]` hosts and mounts their target spaces.
 * `retry` opens those again that failed, and `stop` closes all of them.
 */
export function watchInlineSpaces(
  app: HTMLElement,
  hostSpace: string,
  connect: Connect,
  mountInline: MountInline,
) {
  const active = new Map<
    Element,
    {
      address: string;
      container: HTMLElement;
      close?: () => Promise<void>;
      failed?: boolean;
      token: number;
    }
  >();
  let seq = 0;
  let disposed = false;

  const teardown = async (host: Element): Promise<void> => {
    const state = active.get(host);
    if (!state) return;
    active.delete(host);
    state.token = -1;
    state.container.remove();
    // The view releases its subscription. The shell keeps the engine.
    await state.close?.();
  };

  const showFailure = (
    host: Element,
    entry: { container: HTMLElement; failed?: boolean; token: number },
    token: number,
    message: string,
  ) => {
    if (disposed || active.get(host)?.token !== token) return;
    entry.failed = true;
    const retry = element("button", "Retry");
    retry.type = "button";
    retry.addEventListener("click", () => {
      if (active.get(host) === entry) {
        void teardown(host).then(() => sync());
      }
    });
    entry.container.replaceChildren(element("p", message), retry);
  };

  const sync = () => {
    if (disposed) return;
    const present = new Set(
      app.querySelectorAll(".cf-inline-space[aria-label]"),
    );
    for (const host of [...active.keys()]) {
      if (!present.has(host)) void teardown(host);
    }
    for (const host of present) {
      const address = (host.getAttribute("aria-label") ?? "").trim();
      let targetSpace = "";
      try {
        targetSpace = localSpace(address);
      } catch {
        targetSpace = "";
      }
      if (!targetSpace || targetSpace === hostSpace) {
        void teardown(host);
        continue;
      }
      const existing = active.get(host);
      if (existing && existing.address === address) continue;
      void teardown(host);
      const container = document.createElement("div");
      container.className = "row-inline-space";
      host.append(container);
      const token = ++seq;
      const entry = { address, container, token } as {
        address: string;
        container: HTMLElement;
        close?: () => Promise<void>;
        failed?: boolean;
        token: number;
      };
      active.set(host, entry);
      void (async () => {
        try {
          const connection = await connect(targetSpace);
          if (disposed || active.get(host)?.token !== token) return;
          const resolved = await resolveSettled(connection.driver, address);
          if (disposed || active.get(host)?.token !== token) return;
          if (resolved.kind !== "found") {
            if (resolved.kind === "notFound") {
              connection.forgetPlans(spaceDigest(targetSpace));
            }
            showFailure(host, entry, token, "Inline space unavailable.");
            return;
          }
          const instance = resolved.target.kind === "row" &&
              resolved.target.instance || resolved.entity;
          const description = await describeSettled(
            connection.driver,
            instance,
          );
          if (disposed || active.get(host)?.token !== token) return;
          const ui = interfaceView(resolved, description);
          if (!ui) {
            showFailure(host, entry, token, "Inline space view unavailable.");
            return;
          }
          const close = await mountInline(
            container,
            ui,
            address,
            () => showFailure(host, entry, token, "Inline space unavailable."),
          );
          if (disposed || active.get(host)?.token !== token) {
            await close?.();
            return;
          }
          entry.close = close;
        } catch (error) {
          showFailure(
            host,
            entry,
            token,
            error instanceof Error
              ? error.message
              : "Inline space unavailable.",
          );
        }
      })();
    }
  };

  const observer = new MutationObserver(() => sync());
  observer.observe(app, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["aria-label", "class"],
  });
  sync();
  return {
    retry() {
      for (const [host, entry] of active) {
        if (entry.failed) void teardown(host);
      }
      sync();
    },
    async stop() {
      disposed = true;
      observer.disconnect();
      await Promise.all([...active.keys()].map((host) => teardown(host)));
    },
  };
}

/**
 * Forgets the plans of a missing page (REPLICA-59) and returns the permanent
 * instance of its space if the person can still read it.
 */
export async function reservedInstance(
  { driver, forgetPlans }: Pick<DeviceConnection, "forgetPlans"> & {
    driver: Pick<RowDriver, "resolve">;
  },
  did: string,
) {
  forgetPlans(spaceDigest(did));
  const reserved = await resolveSettled(
    driver,
    `cf://${location.host}/${did}/~space`,
  );
  if (reserved.kind === "unavailable") throw new Error("Server unavailable");
  if (reserved.kind === "found") return reserved.entity;
}

/** Keeps the page of a pattern across a lost connection. */
export interface PatternFrame {
  /** Says on the page that the connection is gone, and keeps the rest. */
  interrupted(): void;

  /**
   * Reads everything around the pattern again after its views have moved to
   * `connection`.
   */
  reconnected(
    connection: DeviceConnection,
    recording: ReturnType<typeof registrationStatus>,
  ): Promise<void>;
}

/** What `displayPanels` drew, for as long as it is on the page. */
export interface Panels {
  /**
   * Set when the page holds a pattern. Any other page is drawn again on the
   * next connection.
   */
  frame?: PatternFrame;

  /** Releases the views while the connection can still carry their requests. */
  close(): Promise<void>;
}

/**
 * Report enrollment separately from the panel mount.
 * A queued retry can still use Home. A rejected enrollment cannot.
 *
 * @param connection Returns the page's connection. If the one that the page has
 *   when the registration starts ends before it fails, there is no notice,
 *   because the page registers again on the next connection.
 */
export async function registrationStatus(
  recording: Promise<boolean>,
  connection: () => Pick<DeviceConnection, "socket"> | undefined = () =>
    undefined,
) {
  const socket = connection()?.socket;
  try {
    if (await recording) {
      return {
        ready: true,
        notice: "Device linked. Recording the delegation is pending.",
      };
    }
    return { ready: true };
  } catch {
    if (socket && socket.readyState !== WebSocket.OPEN) return { ready: false };
    return {
      ready: false,
      notice: "Device registration failed. Reload to try again.",
    };
  }
}

/**
 * Describes an instance. If the server cannot run its plan, this says so in
 * `panel` and returns nothing.
 */
export async function describeRunnable(
  panel: HTMLElement,
  driver: Pick<RowDriver, "describe">,
  instance: string,
) {
  try {
    return await describeSettled(driver, instance);
  } catch (error) {
    if (!(error instanceof RowUnavailable && error.code === "unavailable")) {
      throw error;
    }
    panel.append(
      element("h2", "This page is not available right now"),
      element("p", "The server cannot run it. Its data has not changed."),
    );
  }
}

/**
 * Calls `reopen` when the server can run the plan or the instance is gone.
 * Stops asking when the notice leaves the page.
 */
export async function whenRunnable(
  driver: Pick<RowDriver, "describe">,
  instance: string,
  message: Pick<Element, "isConnected">,
  reopen: () => void,
) {
  for (let wait = 2_000;; wait = Math.min(2 * wait, 60_000)) {
    await new Promise((resolve) => setTimeout(resolve, wait));
    if (!message.isConnected) return;
    try {
      await driver.describe(instance);
    } catch (error) {
      // Resolve the address again if the instance is gone or a limit applies.
      if (!(error instanceof RowUnavailable) || error.code === "unavailable") {
        continue;
      }
    }
    if (message.isConnected) return reopen();
    return;
  }
}

/**
 * Resolves an address. While the server cannot open its space, this asks again,
 * for as long as `panel` is on the page. `panel` says so after `quietMs`, and
 * `waited` is then called once.
 */
export async function resolveOpening(
  panel: HTMLElement,
  driver: Pick<RowDriver, "resolve">,
  address: string,
  waited: () => void = () => {},
  quietMs = SAY_SO_MS,
  signal?: AbortSignal,
) {
  const lines = [
    element("h2", "This page is not available right now"),
    element(
      "p",
      "The server cannot open its space. The page opens when it can.",
    ),
  ];
  let said = false;
  try {
    while (true) {
      try {
        const result = await resolveSettled(driver, address, quietMs);
        if (result.kind !== "unavailable") return result;
      } catch (error) {
        if (!(error instanceof DirectoryBusy)) throw error;
      }
      if (!panel.isConnected || signal?.aborted) {
        throw new Error("Server unavailable");
      }
      if (said) continue;
      said = true;
      panel.append(...lines);
      waited();
    }
  } finally {
    for (const line of lines) line.remove();
  }
}

/** How long a page stays empty before it says that it is loading. */
const loadingDelay = 500;

/**
 * Says beside a page's content that the page is loading if it is still empty
 * after a short delay. The notice goes away with the first content, or at its
 * end. Screen readers announce only what changes in a status line, so the line
 * is there from the start and gets its text later.
 */
export class LoadingNotice {
  #stop = () => {};
  #drawing = false;

  /** Starts to watch `app`, which is in the page and empty. */
  show(app: HTMLElement) {
    const notice = element("p");
    notice.setAttribute("role", "status");
    app.after(notice);
    this.#stop = () => {
      clearTimeout(timer);
      content.disconnect();
      notice.remove();
    };
    const content = new MutationObserver(() => {
      // A pattern draws into a theme element that is empty at first.
      if (app.textContent || app.querySelector(":not(cf-theme)")) this.#stop();
    });
    content.observe(app, { childList: true, subtree: true });
    const timer = setTimeout(() => {
      notice.textContent = "Loading…";
    }, loadingDelay);
  }

  /** Keeps the notice after `end()` until `settled` ends. */
  keepUntil(settled: Promise<void>) {
    this.#drawing = true;
    settled.then(this.#stop, this.#stop);
  }

  /** Opening the page is over, also when it failed. */
  end() {
    if (!this.#drawing) this.#stop();
  }
}

/** Runs `draw` with a notice that ends with it, also when it fails. */
export async function whileLoading<T>(
  draw: (loading: LoadingNotice) => Promise<T>,
) {
  const loading = new LoadingNotice();
  try {
    return await draw(loading);
  } finally {
    loading.end();
  }
}

type PanelArguments = Parameters<typeof drawPanels> extends
  [LoadingNotice, ...infer View] ? View : never;

/** Draws what an address shows, and says that it is loading in the meantime. */
export const displayPanels = (...view: PanelArguments) =>
  whileLoading((loading) => drawPanels(loading, ...view));

/** Mounts a fresh subscription, reusing the same event journal across reconnects. */
async function drawPanels(
  loading: LoadingNotice,
  state: RowLocation,
  device: DeviceIdentity,
  session: RowSession,
  connect: Connect,
  mount?: Mount,
  identitiesControl?: IdentityControls,
  mountInline?: MountInline,
  recording?: ReturnType<typeof registrationStatus>,
): Promise<Panels | undefined> {
  const principal = device.principal;
  const did = localSpace(state.address);
  const root = (space: string) => `cf://${location.host}/${space}/~root`;
  const url = (address: string, panel?: RowLocation["panel"]) =>
    rowLocation(new URL(location.href), { address, panel, embed: state.embed })
      .href;
  const app = element("main");
  if (state.panel) app.className = "row-panel";
  let notices = element("section");
  const notify = (message: string) => {
    if (notices.isConnected) notices.append(element("output", message));
  };
  async function registrationReady() {
    const status = await recording;
    if (status?.notice) notify(status.notice);
    return notices.isConnected && status?.ready !== false;
  }
  const page = element("div");
  page.className = "row-shell";
  const directoryFirst = did === principal || !!state.panel;
  const link = (label: string, href: string) => {
    const anchor = element("a", label);
    anchor.href = href;
    return anchor;
  };
  const directory = (owner = principal) =>
    directoryFor(connect, principal, owner);
  const target = async (space: string, instance: string) =>
    membershipTarget(
      (await connect(space)).driver,
      principal,
      location.host,
      space,
      instance,
    );
  const connecting = connect(did);
  const navigation = spaceNavigation(
    state.panel,
    did === principal,
    url(root(principal)),
    create,
    (panel) => url(panel === "history" ? state.address : root(did), panel),
  );
  const { nav, menu, title, identities, historyLink } = navigation;
  let { list } = navigation;
  if (identitiesControl) {
    identities.append(element("h2", "Acting as"));
    const primaryLabel = principal === device.rootPrincipal
      ? "Primary identity (active)"
      : "Primary identity";
    action(identities, primaryLabel, () => identitiesControl.switchIdentity());
    const personaList = element("div");
    identities.append(personaList);
    action(
      identities,
      "New persona profile",
      () => identitiesControl.createPersona(),
    );
    identitiesControl.listPersonas().then((personas) => {
      if (!personaList.isConnected) return;
      for (const persona of personas) {
        const tag = (persona.label || "Persona") +
          (persona.principal === principal ? " (active)" : "");
        action(
          personaList,
          tag,
          () => identitiesControl.switchIdentity(persona.principal),
        );
      }
    }).catch((error) => {
      if (!notices.isConnected) return;
      notices.append(
        element(
          "p",
          error instanceof Error ? error.message : "Could not load personas.",
        ),
      );
    });
  }
  page.append(element("style", shellStyles), nav, menu);
  // Late invitations and pending actions must leave the pattern in place.
  if (directoryFirst) page.append(notices, app);
  else page.append(app, notices);
  document.body.replaceChildren(page);
  loading.show(app);

  const connection = await connecting;
  // The page outlives its connection. `reconnected` replaces the driver.
  let { driver } = connection;
  let liveRootTitle: string | undefined;
  let currentLink: HTMLAnchorElement | undefined;

  function labelSpace(link: HTMLAnchorElement, value?: string) {
    // A menu read can finish after the root starts publishing titles.
    const label = liveRootTitle !== undefined && link === currentLink
      ? liveRootTitle
      : value;
    link.textContent = label?.trim() || "Space · " + link.title.slice(-6);
  }

  // A closed picker and rows below its scroll window need no reads. The
  // directory socket can serve these snapshots without opening more sessions.
  const reading = new WeakSet<Element>();
  const titles = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting || reading.has(entry.target)) continue;
      const link = entry.target as HTMLAnchorElement;
      reading.add(link);
      rootTitle(driver, link.title).then(
        (value) => labelSpace(link, value),
        () => labelSpace(link),
      ).finally(() => reading.delete(link));
    }
  }, { root: menu });

  async function create() {
    const creator = await connect(did);
    const genesis = newSpace(principal);
    const reply = await creator.exchange({
      kind: "create",
      requestId: creator.nextRequest(),
      genesis,
    });
    if (reply.kind !== "created" || reply.result.kind !== "created") {
      throw new Error("Creation refused");
    }
    const space = didFromDigest(Uint8Array.fromHex(genesis.space));
    const href = url(root(space));
    list.before(link("Open new space", href));
    await joinRowSpace(
      await target(space, reply.result.spaceInstance),
      await directory(),
    );
    location.assign(href);
  }
  const showProposals = async (connection: DeviceConnection) => {
    if (!state.embed && did === principal) {
      await proposalsPanel(notices, device, connection);
    }
  };
  await showProposals(connection);

  /** Empties both lists. A read that still runs fills the old ones. */
  function clearSidebar() {
    const [spaces, messages] = [element("div"), element("section")];
    list.replaceWith(spaces);
    notices.replaceWith(messages);
    list = spaces;
    notices = messages;
  }

  /** Fills both lists once the space is registered, unless they were cleared. */
  async function registeredSidebar(recordVisit: boolean) {
    const mine = notices;
    if (await registrationReady() && mine === notices) {
      await populateSidebar(recordVisit);
    }
  }

  /** Reads everything around the page's own content once more. */
  async function readAgain(connection: DeviceConnection, recordVisit: boolean) {
    titles.disconnect();
    currentLink = undefined;
    clearSidebar();
    await Promise.all([
      showProposals(connection),
      registeredSidebar(recordVisit),
    ]);
  }

  /** Returns whether recovery could have changed access to this address. */
  async function populateSidebar(recordVisit: boolean) {
    const [rows, messages] = [list, notices];
    let pendingHere = false;
    try {
      const personal = await directory();
      const { pending } = await resumeInterrupted(
        messages,
        device,
        connect,
        personal,
        target,
        !state.embed && self === top,
      );
      pendingHere = pending.some((run) => run.did === did);
      if (!messages.isConnected) return pendingHere;
      const spaces = await personal.spaces();
      if (!messages.isConnected) return pendingHere;
      const showSpace = (space: typeof spaces[number]) => {
        const line = element("p");
        const destination = link("", url(root(space.did)));
        destination.title = space.did;
        destination.dir = "auto";
        const saved = space.name.trim();
        if (!saved && space.did === did) currentLink = destination;
        labelSpace(destination, saved);
        if (
          !saved && (liveRootTitle === undefined || destination !== currentLink)
        ) {
          titles.observe(destination);
        }
        if (space.did === did) {
          destination.setAttribute("aria-current", "location");
        }
        const summary = element("span");
        summary.append(destination, element("small", space.role));
        line.append(summary);
        action(line, "Leave", async () => {
          const instance = await (await connect(space.did)).driver
            .spaceInstance();
          await endDismissal(personal, {
            did: space.did,
            membership: space.membershipId,
          });
          await leaveRowSpace(await target(space.did, instance), personal);
          location.assign(url(root(principal)));
        });
        rows.append(line);
      };
      spaces.forEach(showSpace);
      if (
        recordVisit && !state.embed && self === top && messages.isConnected &&
        !pendingHere && !spaces.some((space) => space.did === did)
      ) {
        // Access through everyone alone has no membership identifier for
        // Home to record (SHARE-21).
        try {
          const visited = await target(did, await driver.spaceInstance());
          const entry = await visited.me();
          if (messages.isConnected && entry && entry.role !== "sender") {
            await joinRowSpace(visited, personal);
            const saved = (await personal.spaces()).find((s) => s.did === did);
            if (saved && messages.isConnected) showSpace(saved);
          }
        } catch (error) {
          messages.append(
            element("p", "Could not list this space · " + String(error)),
          );
        }
      }
      for (const offer of await personal.offers()) {
        const sender = [offer.fromName.trim(), offer.fromPrincipal]
          .filter(Boolean).join(" ");
        const line = element(
          "p",
          [offer.title, offer.note, offer.did, "from " + sender]
            .filter((part) => part !== "").join(" · ") + " ",
        );
        action(line, "Accept invitation", async () => {
          await acceptRowOffer(
            await target(offer.did, offer.instance),
            personal,
            offer.delivery,
          );
          location.assign(url(root(offer.did)));
        });
        action(line, "Dismiss", async () => {
          await personal.dismiss(offer.delivery);
          line.remove();
        });
        messages.append(line);
      }
    } catch (error) {
      messages.append(
        element("p", error instanceof Error ? error.message : String(error)),
      );
    }
    return pendingHere;
  }

  const address = parseAddressStrict(state.address).entity
    ? state.address
    : root(did);
  // The list of spaces can come first and wait for Home. The page then
  // already says why nothing opens.
  let waited = false;
  const opening = new AbortController();
  const opened = resolveOpening(
    app,
    driver,
    address,
    () => {
      waited = true;
    },
    undefined,
    opening.signal,
  );
  opened.catch(() => {});
  // Home recovery can retire its own engine. On other spaces, a pending
  // join can make an initially missing address accessible.
  const initial = directoryFirst ? undefined : await opened;
  const deferSidebar = initial?.kind === "found";
  if (!deferSidebar && !await registrationReady()) {
    opening.abort();
    return;
  }
  const retry = !deferSidebar && await populateSidebar(false);
  if (state.panel === "members") {
    opening.abort();
    await membersPanel(app, device, connection, did, directory);
    return;
  }
  await opened;
  const result = initial && !retry
    ? initial
    : await resolveOpening(app, driver, address);
  if (waited && directoryFirst) {
    // Everything around the page was read before its space opened.
    readAgain(connection, false).catch((error) => notify(String(error)));
  }
  if (result.kind === "notFound") {
    const reserved = await reservedInstance(connection, did);
    if (reserved && address === root(did)) {
      await empty(app, driver, reserved);
    } else app.append(element("h2", viewRefusalMessage()));
    return;
  }
  const instance = result.target.kind === "row" && result.target.instance ||
    result.entity;
  try {
    const description = await describeRunnable(app, driver, instance);
    if (!description) {
      const message = app.lastElementChild!;
      whenRunnable(driver, instance, message, () => location.reload());
      return;
    }
    if (state.panel === "inspector") {
      inspect(app, driver, description);
      return;
    }
    const designation = result.target;
    const ui = interfaceView(result, description);
    const history = state.panel === "history";
    if ((!state.panel || history) && ui && mount) {
      app.classList.remove("row-panel");
      if (
        address === root(did) &&
        description.exports.some((e) => e.kind === "title")
      ) {
        liveRootTitle = "";
        if (currentLink) titles.unobserve(currentLink);
      }
      const showTitle = (value: string | undefined, preview = false) => {
        title.textContent = value || "";
        if (!preview && liveRootTitle !== undefined) {
          liveRootTitle = value ?? "";
          if (currentLink) labelSpace(currentLink);
        }
      };
      const unmountHistory = await mountWithHistory(
        app,
        () => driver,
        address,
        ui,
        async (...view) => {
          const mounted = await mount(...view);
          if (mounted) loading.keepUntil(mounted.whenSettled());
          return mounted;
        },
        showTitle,
        historyLink,
        state,
      );
      const inline = !history && mountInline
        ? watchInlineSpaces(app, did, connect, mountInline)
        : undefined;
      const interruption = element(
        "p",
        "Connection interrupted. Reconnecting…",
      );
      interruption.className = "row-interruption";
      interruption.setAttribute("role", "status");
      return {
        frame: {
          interrupted() {
            page.append(interruption);
          },
          async reconnected(connection, registration) {
            interruption.remove();
            ({ driver } = connection);
            recording = registration;
            inline?.retry();
            await readAgain(connection, deferSidebar);
          },
        },
        async close() {
          // Start both teardowns during pagehide, while the socket is open.
          await Promise.all([unmountHistory?.(), inline?.stop()]);
        },
      };
    }
    const requested = designation.kind === "export"
      ? description.exports.find((e) =>
        !e.origin && e.id === designation.export && e.kind === designation.what
      )
      : undefined;
    let view = requested;
    if (history) {
      // Keep explicitly addressed projections editable on a rehearsal branch.
      if (
        !view || view.parameters.length ||
        (view.kind !== "view" && view.kind !== "output")
      ) {
        view = previewExport(description);
      }
    } else if (designation.kind !== "export") {
      view = description.exports.find((e) =>
        e.kind === "view" && !e.name.startsWith("[UI.")
      );
    }
    if (!view || view.kind === "verb") {
      if (history) {
        app.append(
          element("h2", "Space history"),
          element(
            "p",
            "This pattern has no view or output to preview without arguments.",
          ),
        );
      } else inspect(app, driver, description);
      return;
    }
    const output = history && view.kind === "output" && view !== requested;
    const projection = projectionFor(app, driver, instance, view, output);
    if (history) {
      const toolbar = element("header");
      app.before(toolbar);
      const controller = new HistoryScrubberController(
        () => driver,
        projection,
      );
      return {
        close: await mountHistoryScrubber(toolbar, controller, () => {
          location.assign(url(state.address));
          return Promise.resolve();
        }),
      };
    }
    await projection.show(undefined, async (handler, args, binding) => {
      const event = driver.event(handler, args, undefined, binding);
      return await session.invoke(
        event,
        description.exports.find((e) =>
          e.kind === "verb" && e.id === handler &&
          (e.origin?.instance ?? instance) ===
            (view.origin?.instance ?? instance)
        )
          ?.name ?? "Action",
      );
    }, () => {});
    globalThis.addEventListener("pagehide", projection.close, { once: true });
  } finally {
    // Let the session resume journaled actions without waiting for Home.
    if (deferSidebar) {
      registeredSidebar(true)
        .catch(() => notify("Could not load the sidebar."));
    }
  }
}
