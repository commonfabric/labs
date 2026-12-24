/**
 * Drives the page `displayPanels()` draws in a happy-dom document, against a
 * deployment the test answers for, across a lost connection and the next one.
 */

import { expect } from "@std/expect";

import type { ViewSubscription } from "@commonfabric/client";
import type { Described } from "@commonfabric/client/protocol";
import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  type RowDriver,
  type RowSession,
  spaceDigest,
} from "@commonfabric/lib-shell";
import { describe, it } from "@commonfabric/test-support/test";

// The happy-dom document the page draws into.
import "../../ui/src/v2/test-utils/dom.ts";
import {
  type Connect,
  displayPanels,
  type MountInline,
  registrationStatus,
} from "../src/panels.ts";
import type { Mount } from "../src/pattern-history.ts";
import { installGlobals } from "./browser-globals.ts";

type Resolved = Awaited<ReturnType<RowDriver["resolve"]>>;

const principal = didFromDigest(new Uint8Array(32).fill(1));
const here = didFromDigest(new Uint8Array(32).fill(2));
const elsewhere = didFromDigest(new Uint8Array(32).fill(3));
const further = didFromDigest(new Uint8Array(32).fill(4));
const device = { principal, rootPrincipal: principal } as DeviceIdentity;
const interrupted = "Connection interrupted. Reconnecting…";
const noDirectory = "Error: Personal directory not installed";

/** The address of the root of the space `did` on this page's deployment. */
function rootOf(did: string) {
  return `cf://${location.host}/${did}/~root`;
}

/** An export of `kind` that delivers records with no fields. */
function readable(
  kind: "view" | "output",
  id: number,
  name: string,
): Described["exports"][number] {
  return {
    kind,
    id,
    name,
    parameters: [],
    effects: [],
    requirements: [],
    work: {
      rowsReturned: true,
      changesSinceRead: false,
      relationsScanned: [],
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    },
    rows: { kind: "record", fields: [] },
  };
}

/** An interface that draws its instance through a `[UI]` view. */
const withInterface: Described = {
  kind: "described",
  seq: 1n,
  requestId: 1,
  lineage: "aa".repeat(32),
  planHash: "bb".repeat(32),
  exports: [readable("view", 7, "[UI]")],
};

/** A personal directory with the lists the sidebar reads. */
const personalDirectory: Described = {
  ...withInterface,
  exports: ["spaces", "pendingRuns", "activeOffers"].map((name, i) =>
    readable("output", i + 1, name)
  ),
};

/** The root of `did`, an instance whose identifier is the space's own digest. */
function found(did: string): Resolved {
  return {
    kind: "found",
    target: {
      kind: "instance",
      lineage: withInterface.lineage,
      plan: withInterface.planHash,
    },
    space: spaceDigest(did),
    entity: spaceDigest(did),
    canonical: rootOf(did),
  };
}

/**
 * A deployment the page reaches over one connection after another. Each
 * connection is numbered, and every request records the number of the one
 * that carried it, with the address it resolved or `spaceInstance`. Every list
 * is empty. The roots of the spaces other than the principal's are
 * found and draw an interface; the principal's personal directory is not
 * installed. A test answers otherwise for an address in `answers`, for an
 * instance in `interfaces`, and for a space it cannot connect to in
 * `unreachable`.
 */
function deployment() {
  let current = 1;
  const requests: { connection: number; request: string }[] = [];
  const answers = new Map<
    string,
    (connection: number) => Resolved | Promise<Resolved>
  >();
  const unreachable = new Map<string, Error>();
  const interfaces = new Map<string, Described>();
  let arrived = Promise.withResolvers<void>();

  const connect: Connect = (did) => {
    const failure = unreachable.get(did);
    if (failure) return Promise.reject(failure);
    const connection = current;
    const record = (request: string) => {
      requests.push({ connection, request });
      arrived.resolve();
      arrived = Promise.withResolvers();
    };
    const driver: Pick<
      RowDriver,
      "resolve" | "describe" | "list" | "spaceInstance"
    > = {
      async resolve(address) {
        record(address);
        const answer = answers.get(address);
        if (answer) return await answer(connection);
        return address === rootOf(principal) || address.endsWith("~space")
          ? { kind: "notFound" }
          : found(localDid(address));
      },
      describe: (instance) =>
        Promise.resolve(interfaces.get(instance!) ?? withInterface),
      list: () => Promise.resolve([]),
      spaceInstance() {
        record("spaceInstance");
        return Promise.resolve(spaceDigest(did));
      },
    };
    return Promise.resolve({ driver } as DeviceConnection);
  };

  return {
    connect,
    requests,
    answers,
    unreachable,
    interfaces,

    /** Resolves once the connection numbered `connection` has made `request`. */
    async asked(request: string, connection: number) {
      while (
        !requests.some((r) =>
          r.request === request && r.connection === connection
        )
      ) await arrived.promise;
    },

    /** The numbers of the connections that made `request`, in order. */
    carried(request: string) {
      return requests.filter((r) => r.request === request)
        .map((r) => r.connection);
    },

    /** Drops the connection, and returns the next one to the page's space. */
    reconnect() {
      current++;
      return connect(here);
    },
  };
}

/** The space `did` named in `address`. */
function localDid(address: string) {
  return address.split("/")[3];
}

/**
 * A pattern mount that draws a text field, and a host for an embedded view of
 * each of `embedded`, and counts the times it was mounted and closed.
 */
function pattern(...embedded: string[]) {
  const mounted: ViewSubscription[] = [];
  let closed = 0;
  const mount: Mount = (root, sub) => {
    mounted.push(sub);
    const field = document.createElement("input");
    field.value = "a draft";
    root.append(field);
    for (const address of embedded) {
      const host = document.createElement("div");
      host.className = "cf-inline-space";
      host.setAttribute("aria-label", address);
      root.append(host);
    }
    return Promise.resolve({
      close() {
        closed++;
        return Promise.resolve();
      },
      whenSettled: () => Promise.resolve(),
    });
  };
  return {
    mount,
    mounted,
    get closed() {
      return closed;
    },
  };
}

/** One embedded view that `inlineViews()` mounted. */
interface InlineView {
  root: HTMLElement;
  sub: ViewSubscription;
  address: string;
  withdraw: () => void;
  closed: boolean;
}

/** An inline mount that records each embedded view it draws. */
function inlineViews() {
  const views: InlineView[] = [];
  let added = Promise.withResolvers<void>();
  const mountInline: MountInline = (root, sub, address, withdraw) => {
    const view = { root, sub, address, withdraw, closed: false };
    views.push(view);
    root.append(document.createElement("output"));
    added.resolve();
    added = Promise.withResolvers();
    return Promise.resolve(() => {
      view.closed = true;
      return Promise.resolve();
    });
  };
  return {
    views,
    mountInline,

    /** Resolves once `count` views have been mounted in all. */
    async mounted(count: number) {
      while (views.length < count) await added.promise;
    },
  };
}

/** Resolves when `node` next gains or loses a child. */
function childrenChange(node: Node) {
  const { promise, resolve } = Promise.withResolvers<void>();
  const observer = new MutationObserver(() => {
    observer.disconnect();
    resolve();
  });
  observer.observe(node, { childList: true });
  return promise;
}

/** The section of the page that holds its notices. */
function notices() {
  return document.querySelector<HTMLElement>(".cf-shell > section")!;
}

/** The texts of the children of `node`. */
function texts(node: Element) {
  return [...node.children].map((child) => child.textContent);
}

/** Draws the page of the root of `here`, holding the pattern `drawn`. */
async function show(
  server: ReturnType<typeof deployment>,
  drawn: ReturnType<typeof pattern>,
  inline = inlineViews(),
) {
  const panels = await displayPanels(
    { address: rootOf(here), embed: false },
    device,
    {} as RowSession,
    server.connect,
    drawn.mount,
    undefined,
    inline.mountInline,
  );
  if (!panels?.frame) throw new Error("Expected a page that holds a pattern");
  return { panels, frame: panels.frame, inline };
}

describe("displayPanels()", () => {
  describe("on a page that holds a pattern", () => {
    it("mounts the interface of the space's root once", async () => {
      const server = deployment();
      const drawn = pattern();
      const { panels } = await show(server, drawn);

      expect(drawn.mounted).toEqual([{
        space: spaceDigest(here),
        instance: spaceDigest(here),
        view: 7,
        subId: 1,
        parameters: new Uint8Array(),
        window: { cursor: new Uint8Array(), count: 65536 },
        includeChanges: false,
      }]);
      expect(document.querySelector("main input")).not.toBeNull();
      await panels.close();
    });

    it("keeps the pattern and its typed draft while the connection is interrupted, and removes its notice once the views have moved", async () => {
      const server = deployment();
      const drawn = pattern();
      const { panels, frame } = await show(server, drawn);
      const field = document.querySelector<HTMLInputElement>("main input")!;
      field.value = "typed before the connection dropped";
      expect(document.querySelector("[role=status]")).toBeNull();

      frame.interrupted();

      expect(document.querySelector("[role=status]")?.textContent).toBe(
        interrupted,
      );
      expect(document.querySelector("main input")).toBe(field);
      expect(field.value).toBe("typed before the connection dropped");
      expect(drawn.closed).toBe(0);

      await frame.reconnected(
        await server.reconnect(),
        registrationStatus(Promise.resolve(false)),
      );

      expect(document.querySelector("[role=status]")).toBeNull();
      expect(document.querySelector("main input")).toBe(field);
      expect(field.value).toBe("typed before the connection dropped");
      expect(drawn.mounted.length).toBe(1);
      expect(drawn.closed).toBe(0);
      await panels.close();
    });

    it("records the visit through the new connection after a reconnection", async () => {
      // The visit is recorded only on a top-level page, with a personal
      // directory that does not list the space yet.
      const restore = installGlobals({ top: self });
      try {
        const server = deployment();
        server.answers.set(rootOf(principal), () => found(principal));
        server.interfaces.set(spaceDigest(principal), personalDirectory);
        const { panels, frame } = await show(server, pattern());
        await server.asked("spaceInstance", 1);
        frame.interrupted();

        await frame.reconnected(
          await server.reconnect(),
          registrationStatus(Promise.resolve(false)),
        );

        expect(server.carried("spaceInstance")).toEqual([1, 2]);
        await panels.close();
      } finally {
        restore();
      }
    });

    it("reads the sidebar again on the new connection, and a read begun on the lost connection does not reach the new lists", async () => {
      const server = deployment();
      const late = Promise.withResolvers<Resolved>();
      server.answers.set(
        rootOf(principal),
        (connection) => connection === 1 ? late.promise : { kind: "notFound" },
      );
      const { panels, frame } = await show(server, pattern());
      await server.asked(rootOf(principal), 1);
      const lost = notices();
      frame.interrupted();
      const next = await server.reconnect();

      const reconnecting = frame.reconnected(
        next,
        registrationStatus(Promise.resolve(false)),
      );
      const fresh = notices();
      const filled = childrenChange(fresh);
      await reconnecting;
      await filled;
      expect(fresh).not.toBe(lost);
      expect(lost.isConnected).toBe(false);
      expect(texts(fresh)).toEqual([noDirectory]);

      // The read of the lost connection ends now, and fills only its own list.
      const answered = childrenChange(lost);
      late.resolve({ kind: "notFound" });
      await answered;
      expect(texts(lost)).toEqual([noDirectory]);
      expect(texts(fresh)).toEqual([noDirectory]);
      expect(
        server.carried(rootOf(principal)),
      ).toEqual([1, 2]);
      await panels.close();
    });

    it("does not read the sidebar for a registration that resolves after a later reconnection", async () => {
      const server = deployment();
      const { panels, frame } = await show(server, pattern());
      await server.asked(rootOf(principal), 1);
      const late = Promise.withResolvers<boolean>();
      frame.interrupted();
      const first = frame.reconnected(
        await server.reconnect(),
        registrationStatus(late.promise),
      );
      frame.interrupted();
      await frame.reconnected(
        await server.reconnect(),
        registrationStatus(Promise.resolve(false)),
      );
      expect(texts(notices())).toEqual([noDirectory]);

      late.resolve(false);
      await first;

      expect(server.carried(rootOf(principal))).toEqual([1, 3]);
      expect(texts(notices())).toEqual([noDirectory]);
      await panels.close();
    });

    it("says that the device registration failed and does not read the sidebar again", async () => {
      const server = deployment();
      const { panels, frame } = await show(server, pattern());
      await server.asked(rootOf(principal), 1);
      frame.interrupted();
      const next = await server.reconnect();

      await frame.reconnected(
        next,
        registrationStatus(Promise.reject(new Error("refused"))),
      );

      expect(texts(notices())).toEqual([
        "Device registration failed. Reload to try again.",
      ]);
      expect(server.carried(rootOf(principal))).toEqual([1]);
      await panels.close();
    });
  });

  describe("embedded spaces", () => {
    it("mounts the interface of another space inside its host", async () => {
      const { panels, inline } = await show(
        deployment(),
        pattern(rootOf(elsewhere)),
      );
      await inline.mounted(1);

      const [view] = inline.views;
      expect(view.address).toBe(rootOf(elsewhere));
      expect(view.sub.space).toBe(spaceDigest(elsewhere));
      expect(view.sub.view).toBe(7);
      expect(view.root.className).toBe("cf-shell-inline-space");
      expect(view.root.parentElement?.getAttribute("aria-label")).toBe(
        rootOf(elsewhere),
      );
      await panels.close();
    });

    it("does not mount an embedded view of the page's own space or of another deployment", async () => {
      const { panels, inline } = await show(
        deployment(),
        pattern(
          rootOf(here),
          `cf://deployment.invalid/${further}/~root`,
          rootOf(elsewhere),
        ),
      );
      // The shell reads every host in one pass, so the other space's mount
      // follows its decision about the page's own.
      await inline.mounted(1);

      expect(inline.views.map((view) => view.address)).toEqual([
        rootOf(elsewhere),
      ]);
      expect(document.querySelectorAll(".cf-shell-inline-space").length).toBe(
        1,
      );
      await panels.close();
    });

    it("says that an embedded space is unavailable when its address is not found", async () => {
      const server = deployment();
      server.answers.set(rootOf(elsewhere), () => ({ kind: "notFound" }));
      const { panels, inline } = await show(server, pattern(rootOf(elsewhere)));
      const container = document.querySelector(".cf-shell-inline-space")!;
      if (!container.childElementCount) await childrenChange(container);

      expect(texts(container)).toEqual(["Inline space unavailable.", "Retry"]);
      expect(inline.views).toEqual([]);
      await panels.close();
    });

    it("says that an embedded space has no view when its root draws no interface", async () => {
      const server = deployment();
      server.interfaces.set(spaceDigest(elsewhere), {
        ...withInterface,
        exports: [],
      });
      const { panels, inline } = await show(server, pattern(rootOf(elsewhere)));
      const container = document.querySelector(".cf-shell-inline-space")!;
      if (!container.childElementCount) await childrenChange(container);

      expect(texts(container)).toEqual([
        "Inline space view unavailable.",
        "Retry",
      ]);
      expect(inline.views).toEqual([]);
      await panels.close();
    });

    it("closes an embedded view whose host leaves the pattern, and keeps the others", async () => {
      const { panels, inline } = await show(
        deployment(),
        pattern(rootOf(elsewhere), rootOf(further)),
      );
      await inline.mounted(2);
      const leaving = inline.views.find((v) =>
        v.address === rootOf(elsewhere)
      )!;
      const staying = inline.views.find((v) => v.address === rootOf(further))!;
      const host = leaving.root.parentElement!;

      const removed = childrenChange(host);
      host.remove();
      await removed;

      expect(leaving.closed).toBe(true);
      expect(staying.closed).toBe(false);
      expect(staying.root.isConnected).toBe(true);
      await panels.close();
    });

    it("replaces a withdrawn embedded view with a notice and a Retry button", async () => {
      const { panels, inline } = await show(
        deployment(),
        pattern(rootOf(elsewhere)),
      );
      await inline.mounted(1);
      const [view] = inline.views;

      view.withdraw();

      expect(texts(view.root)).toEqual(["Inline space unavailable.", "Retry"]);
      await panels.close();
    });

    it("opens a withdrawn embedded view again when Retry is pressed", async () => {
      const { panels, inline } = await show(
        deployment(),
        pattern(rootOf(elsewhere)),
      );
      await inline.mounted(1);
      const [view] = inline.views;
      view.withdraw();

      const notice = [...view.root.children];
      view.root.querySelector("button")!.click();
      await inline.mounted(2);
      const [, replacement] = inline.views;

      expect(view.root.isConnected).toBe(false);
      expect(replacement.address).toBe(rootOf(elsewhere));
      expect(replacement.root.isConnected).toBe(true);

      // The first view withdraws again after its replacement has mounted.
      view.withdraw();

      expect(texts(replacement.root)).toEqual([""]);
      expect(replacement.root.querySelector("output")).not.toBeNull();
      // Its own notice, now off the page, keeps the nodes it had.
      const kept = [...view.root.children];
      expect(kept.length).toBe(notice.length);
      kept.forEach((node, i) => expect(node).toBe(notice[i]));
      await panels.close();
    });

    it("opens a withdrawn embedded view again on a new connection, and leaves a working one in place", async () => {
      const server = deployment();
      const { panels, frame, inline } = await show(
        server,
        pattern(rootOf(elsewhere), rootOf(further)),
      );
      await inline.mounted(2);
      const withdrawn = inline.views.find((v) =>
        v.address === rootOf(elsewhere)
      )!;
      const working = inline.views.find((v) => v.address === rootOf(further))!;
      withdrawn.withdraw();
      frame.interrupted();

      await frame.reconnected(
        await server.reconnect(),
        registrationStatus(Promise.resolve(false)),
      );
      await inline.mounted(3);

      expect(inline.views[2].address).toBe(rootOf(elsewhere));
      expect(withdrawn.root.isConnected).toBe(false);
      expect(working.closed).toBe(false);
      expect(working.root.isConnected).toBe(true);
      expect(server.carried(rootOf(elsewhere))).toEqual([1, 2]);
      await panels.close();
    });

    it("shows why an embedded space could not be reached, with a Retry button", async () => {
      const server = deployment();
      server.unreachable.set(elsewhere, new Error("Server unavailable"));
      const { panels, inline } = await show(
        server,
        pattern(rootOf(elsewhere)),
      );
      // The shell adds its container to the host before it connects.
      const container = document.querySelector(".cf-shell-inline-space")!;
      if (!container.childElementCount) await childrenChange(container);

      expect(texts(container)).toEqual(["Server unavailable", "Retry"]);
      expect(inline.views).toEqual([]);
      await panels.close();
    });

    it("closes every embedded view on `close()`", async () => {
      const { panels, inline } = await show(
        deployment(),
        pattern(rootOf(elsewhere), rootOf(further)),
      );
      await inline.mounted(2);

      await panels.close();

      expect(inline.views.map((view) => view.closed)).toEqual([true, true]);
      expect(document.querySelectorAll(".cf-shell-inline-space").length).toBe(
        0,
      );
    });
  });

  describe("on a page that holds no pattern", () => {
    it("returns nothing to keep, and says the address was not found", async () => {
      const server = deployment();
      server.answers.set(rootOf(here), () => ({ kind: "notFound" }));

      const panels = await displayPanels(
        { address: rootOf(here), embed: false },
        device,
        {} as RowSession,
        server.connect,
        pattern().mount,
      );

      expect(panels).toBeUndefined();
      expect(document.querySelector("main h2")?.textContent).toBe(
        "Address not found",
      );
    });
  });
});
