/** Routes canonical locations to the authenticated directory and space views. */

import {
  type DeviceIdentity,
  didFromDigest,
  interfaceView,
  newSpace,
  type RowDriver,
  type RowSession,
} from "@commonfabric/lib-shell/row";
import type { ViewSubscription } from "@commonfabric/row-client";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import {
  type Described,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";

import { action, element } from "./controls.ts";
import {
  HistoryScrubberController,
  mountHistoryScrubber,
  projectedHistoryView,
} from "./history-scrubber.ts";
import {
  acceptRowOffer,
  joinRowSpace,
  leaveRowSpace,
  resumeRun,
} from "./leave.ts";
import { type RowLocation, rowLocation } from "./location.ts";
import { committed, membersPanel } from "./members.ts";
import {
  type Connect,
  directoryFor,
  localSpace,
  membershipTarget,
} from "./membership.ts";
import { proposalsPanel } from "./proposals.ts";
import { resumeSpaceAct } from "./space-act.ts";
import { projectedRows } from "./projected-rows.ts";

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
async function empty(panel: HTMLElement, driver: RowDriver, instance: string) {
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

/** Mounts a fresh subscription, reusing the same event journal across reconnects. */
export async function displayPanels(
  state: RowLocation,
  device: DeviceIdentity,
  session: RowSession,
  connect: Connect,
  mount?: (root: HTMLElement, sub: ViewSubscription) => Promise<void>,
) {
  const principal = device.principal;
  const did = localSpace(state.address);
  const root = (space: string) => `cf://${location.host}/${space}/~root`;
  const url = (address: string, panel?: RowLocation["panel"]) =>
    rowLocation(new URL(location.href), { address, panel, embed: state.embed })
      .href;
  const nav = element("nav"), app = element("main"), sidebar = element("aside");
  const page = element("div");
  page.style.cssText =
    "max-width:64rem;margin:auto;padding:2rem;overflow-wrap:anywhere;font:16px/1.6 system-ui";
  nav.style.cssText = "display:flex;gap:1rem;flex-wrap:wrap";
  const link = (label: string, href: string) => {
    const anchor = element("a", label);
    anchor.href = href;
    return anchor;
  };
  nav.append(link("Space", url(root(did))));
  for (const panel of ["members", "history", "inspector"] as const) {
    nav.append(
      link(panel[0].toUpperCase() + panel.slice(1), url(root(did), panel)),
    );
  }
  // A late list of spaces must not move a pattern under the pointer.
  const directoryFirst = did === principal || !!state.panel;
  if (directoryFirst) page.append(nav, sidebar, app);
  else page.append(nav, app, sidebar);
  document.body.replaceChildren(page);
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
  const connection = await connect(did);
  const { driver } = connection;
  const create = async () => {
    const genesis = newSpace(principal);
    const reply = await connection.exchange({
      kind: "create",
      requestId: connection.nextRequest(),
      genesis,
    });
    if (reply.kind !== "created" || reply.result.kind !== "created") {
      throw new Error("Creation refused");
    }
    const space = didFromDigest(Uint8Array.fromHex(genesis.space));
    const href = url(root(space));
    sidebar.append(link("Open new space", href));
    await joinRowSpace(
      await target(space, reply.result.spaceInstance),
      await directory(),
    );
    location.assign(href);
  };
  sidebar.append(
    element("h2", "My Spaces"),
    link("Personal space", url(root(principal))),
    " ",
  );
  action(sidebar, "Create a space", create);
  if (!state.embed && did === principal) {
    await proposalsPanel(sidebar, device, connection);
  }

  /** Returns whether recovery could have changed access to this address. */
  async function populateSidebar(recordVisit: boolean) {
    let pendingHere = false;
    try {
      const personal = await directory();
      if (!state.embed && self === top) {
        for (const pending of await personal.pendingSpaceActs()) {
          action(sidebar, "Resume space action", async () => {
            await resumeSpaceAct(device, connect, personal, pending);
            location.reload();
          });
        }
      }
      const pending = await personal.pending();
      pendingHere = pending.some((run) => run.did === did);
      for (const run of pending) {
        if (!sidebar.isConnected) return pendingHere;
        try {
          const status = await resumeRun(
            personal,
            await target(run.did, run.instance),
            run.id,
          );
          if (status === "needs-secret") {
            sidebar.append(
              element(
                "p",
                "Join pending. Reopen the original invitation link for " +
                  run.did,
              ),
            );
          }
        } catch (error) {
          sidebar.append(
            element("p", run.kind + " pending · " + String(error)),
          );
        }
      }
      const spaces = await personal.spaces();
      const showSpace = (space: typeof spaces[number]) => {
        const line = element("p");
        line.append(
          link(space.name || space.did, url(root(space.did))),
          " · " + space.role + " ",
        );
        action(line, "Leave", async () => {
          const instance = await (await connect(space.did)).driver
            .spaceInstance();
          await leaveRowSpace(await target(space.did, instance), personal);
          location.assign(url(root(principal)));
        });
        sidebar.append(line);
      };
      spaces.forEach(showSpace);
      if (
        recordVisit && !state.embed && self === top && sidebar.isConnected &&
        !pendingHere && !spaces.some((space) => space.did === did)
      ) {
        // Access through everyone alone has no membership identifier for
        // Home to record (SHARE-21).
        try {
          const visited = await target(did, await driver.spaceInstance());
          const entry = await visited.me();
          if (sidebar.isConnected && entry && entry.role !== "sender") {
            await joinRowSpace(visited, personal);
            const saved = (await personal.spaces()).find((s) => s.did === did);
            if (saved) showSpace(saved);
          }
        } catch (error) {
          sidebar.append(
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
        sidebar.append(line);
      }
    } catch (error) {
      sidebar.append(element("p", String(error)));
    }
    return pendingHere;
  }

  const address = parseAddressStrict(state.address).entity
    ? state.address
    : root(did);
  // Home recovery can retire its own engine. On other spaces, a pending
  // join can make an initially missing address accessible.
  const initial = directoryFirst ? undefined : await driver.resolve(address);
  const deferSidebar = initial?.kind === "found";
  const retry = !deferSidebar && await populateSidebar(false);
  if (state.panel === "members") {
    await membersPanel(app, device, connection, did, directory);
    return;
  }
  const result = initial && !retry ? initial : await driver.resolve(address);
  if (result.kind === "unavailable") throw new Error("Server unavailable");
  if (result.kind === "notFound") {
    const reserved = await driver.resolve(
      root(did).replace(/~root$/, "~space"),
    );
    if (reserved.kind === "unavailable") throw new Error("Server unavailable");
    if (reserved.kind === "found" && address === root(did)) {
      await empty(app, driver, reserved.entity);
    } else app.append(element("h2", "Address not found"));
    return;
  }
  const instance = result.target.kind === "row" && result.target.instance ||
    result.entity;
  const description = await driver.describe(instance);
  if (state.panel === "inspector") {
    inspect(app, driver, description);
    return;
  }
  const designation = result.target;
  const ui = interfaceView(result, description);
  if (!state.panel && ui && mount) {
    try {
      await mount(app, ui);
    } finally {
      // Let the session resume journaled actions without waiting for Home.
      if (deferSidebar && sidebar.isConnected) void populateSidebar(true);
    }
    return;
  }
  if (deferSidebar && sidebar.isConnected) await populateSidebar(true);
  const view = description.exports.find((e) =>
    designation.kind === "export"
      ? e.id === designation.export && e.kind === designation.what
      : e.kind === "view"
  );
  if (!view || view.kind === "verb") {
    inspect(app, driver, description);
    return;
  }
  const projection = projectedHistoryView(driver, {
    instance,
    view: view.id,
    subId: 1,
  }, projectedRows(app));
  if (state.panel === "history") {
    const toolbar = element("header");
    app.before(toolbar);
    const controller = new HistoryScrubberController(driver, projection);
    return await mountHistoryScrubber(toolbar, controller);
  }
  await projection.show(undefined, async (handler, args, binding) => {
    const event = driver.event(handler, args, undefined, binding);
    return await session.invoke(
      event,
      description.exports.find((e) => e.kind === "verb" && e.id === handler)
        ?.name ?? "Action",
    );
  }, () => {});
  globalThis.addEventListener("pagehide", projection.close, { once: true });
}
