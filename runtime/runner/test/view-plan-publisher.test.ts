import { expect } from "@std/expect";
import { spy, stub } from "@std/testing/mock";

import { Identity } from "@commonfabric/identity";
import {
  resolveScopeKey,
  type SessionViewInterest,
} from "@commonfabric/memory/v2";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { COMPONENT_READ_CONTRACT_VERSION } from "../src/component-read-contract.ts";
import { ViewPlanPublisher } from "../src/executor/view-plan-publisher.ts";
import { isNormalizedFullLink } from "../src/link-types.ts";
import { toMemorySpaceAddress } from "../src/link-utils.ts";
import { rawMetaWriteAuthorization } from "../src/meta-seam.ts";
import type { EventHandler } from "../src/scheduler/types.ts";
import { rendererVDOMSchema } from "../src/schemas.ts";
import { Runtime } from "../src/runtime.ts";
import type { SpaceReplica } from "../src/storage/v2.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { viewInputFingerprint } from "../src/view-input-basis.ts";
import type { ViewExecutionNode } from "../src/view-replication.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const signer = await Identity.fromPassphrase("view plan invalidation");
const space = signer.did();

describe("view plan publisher", () => {
  let fixture: Awaited<ReturnType<typeof setup>>;

  async function setup() {
    const server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: EmulatedStorageManager.connectTo(server, { as: signer }),
    });
    const root = runtime.getCell(space, "view", undefined);
    const output = runtime.getCell<number>(space, "output", { type: "number" });
    const input = runtime.getCell<number>(space, "input", { type: "number" });
    const hidden = runtime.getCell<number>(space, "hidden", { type: "number" });
    await runtime.editWithRetry((tx) => {
      input.withTx(tx).set(1);
      output.withTx(tx).set(2);
      hidden.withTx(tx).set(3);
      root.withTx(tx).set({
        $UI: { type: "vnode", name: "div", props: {}, children: [output] },
      });
    });
    await runtime.storageManager.synced();
    const interest: SessionViewInterest = {
      handle: {
        sessionId: "viewer",
        sessionEpoch: "session",
        viewEpoch: "view",
        viewId: "screen",
        revision: 0,
      },
      principal: signer.did(),
      attached: true,
      view: {
        id: "screen",
        revision: 0,
        mode: "speculate",
        componentContractVersion: COMPONENT_READ_CONTRACT_VERSION,
        query: {
          roots: [{
            id: root.getAsNormalizedFullLink().id,
            selector: { path: [] },
          }],
        },
      },
    };
    const nodes: ViewExecutionNode[] = [{
      id: "producer",
      kind: "computation",
      current: true,
      piece: root.getAsNormalizedFullLink(),
      writes: [toMemorySpaceAddress(output.getAsNormalizedFullLink())],
      log: {
        reads: [toMemorySpaceAddress(input.getAsNormalizedFullLink())],
        shallowReads: [],
        writes: [toMemorySpaceAddress(output.getAsNormalizedFullLink())],
      },
    }];
    const views = [interest];
    const interests = stub(server, "viewInterestsForSpace", () => [...views]);
    const observations = stub(
      runtime.scheduler,
      "viewExecutionNodes",
      () => nodes,
    );
    const publications = stub(
      server,
      "setViewSelection",
      () => Promise.resolve(true),
    );
    const reads = spy(runtime, "readTx");
    const links = spy(runtime, "getCellFromLink");
    return {
      server,
      runtime,
      root,
      output,
      input,
      hidden,
      interest,
      nodes,
      interests,
      views,
      observations,
      publications,
      reads,
      links,
      publisher: new ViewPlanPublisher(),
    };
  }

  beforeEach(async () => {
    fixture = await setup();
  });
  afterEach(async () => {
    fixture.publisher.dispose();
    fixture.reads.restore();
    fixture.links.restore();
    fixture.publications.restore();
    fixture.observations.restore();
    fixture.interests.restore();
    await fixture.runtime.storageManager.synced();
    await fixture.runtime.dispose();
    await fixture.server.close();
  });

  const publish = () =>
    fixture.publisher.publish(fixture.runtime, fixture.server, space);

  it("reuses the UI walk and certificates across quiet cycles and unrelated writes", async () => {
    await publish();
    const initialReads = fixture.reads.calls.length;
    expect(initialReads).toBeGreaterThan(0);
    await publish();
    expect(fixture.reads.calls).toHaveLength(initialReads);
    await fixture.runtime.editWithRetry((tx) =>
      fixture.hidden.withTx(tx).set(4)
    );
    const before = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls).toHaveLength(before);
    expect(fixture.publications.calls).toHaveLength(1);
  });

  it("refreshes producer currency without repeating the UI walk", async () => {
    await publish();
    expect(fixture.publications.calls.at(-1)!.args[2].producers?.[0].basis)
      .toBeDefined();
    fixture.nodes[0].current = false;
    const before = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls.length - before).toBe(1);
    expect(fixture.publications.calls.at(-1)!.args[2].producers?.[0].basis)
      .toBeUndefined();
  });

  it("refreshes fingerprints for upstream input changes while retaining the UI walk", async () => {
    await publish();
    const previous = fixture.publications.calls.at(-1)!.args[2].producers?.[0]
      .basis;
    await fixture.runtime.editWithRetry((tx) =>
      fixture.input.withTx(tx).set(5)
    );
    const before = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls.length - before).toBe(1);
    expect(fixture.publications.calls.at(-1)!.args[2].producers?.[0].basis).not
      .toEqual(previous);
  });

  it("indexes a producer's basis again from the log its next run reports", async () => {
    // The publisher keeps each producer's sorted surfaces by the log they
    // were taken from. A node that runs again reports a new log, here one
    // that reads another cell, and its basis must name that cell alone.
    await publish();
    const basisReadIds = () =>
      fixture.publications.calls.at(-1)!.args[2].producers?.[0].basis?.reads
        .map((read) => read.id);
    expect(basisReadIds()).toEqual([
      fixture.input.getAsNormalizedFullLink().id,
    ]);
    fixture.nodes[0].log = {
      reads: [toMemorySpaceAddress(fixture.hidden.getAsNormalizedFullLink())],
      shallowReads: [],
      writes: [toMemorySpaceAddress(fixture.output.getAsNormalizedFullLink())],
    };
    await publish();
    expect(basisReadIds()).toEqual([
      fixture.hidden.getAsNormalizedFullLink().id,
    ]);
  });

  it("incorporates a handler's new observations without repeating the UI walk", async () => {
    const stream = fixture.runtime.getCell<unknown>(space, "click", {
      asCell: ["stream"],
    });
    await fixture.runtime.editWithRetry((tx) => {
      fixture.root.withTx(tx).set({
        $UI: {
          type: "vnode",
          name: "button",
          props: { onClick: stream },
          children: [fixture.output],
        },
      });
    });
    await fixture.runtime.storageManager.synced();
    await publish();
    fixture.nodes.push({
      id: "click-handler",
      kind: "handler",
      piece: fixture.root.getAsNormalizedFullLink(),
      stream: stream.getAsNormalizedFullLink(),
      writes: [toMemorySpaceAddress(fixture.input.getAsNormalizedFullLink())],
      log: {
        reads: [toMemorySpaceAddress(fixture.hidden.getAsNormalizedFullLink())],
        shallowReads: [],
        writes: [],
      },
    });
    const before = fixture.links.calls.length;
    await publish();
    expect(
      fixture.links.calls.slice(before).filter((call) =>
        call.args[1] === rendererVDOMSchema
      ),
    ).toHaveLength(0);
    const selection = fixture.publications.calls.at(-1)!.args[2];
    expect(selection.eligibleActions).toContain("click-handler");
    expect(selection.eligibleActions).toContain("producer");
    expect(selection.inputs?.map((input) => input.id)).toContain(
      fixture.hidden.getAsNormalizedFullLink().id,
    );
    fixture.nodes[1].log = { reads: [], shallowReads: [], writes: [] };
    await publish();
    expect(
      fixture.links.calls.slice(before).filter((call) =>
        call.args[1] === rendererVDOMSchema
      ),
    ).toHaveLength(0);
    expect(
      fixture.publications.calls.at(-1)!.args[2].inputs?.map((input) =>
        input.id
      ),
    )
      .not.toContain(fixture.hidden.getAsNormalizedFullLink().id);
  });

  it("retains invalidations received during publication and while disconnected", async () => {
    fixture.publications.restore();
    fixture.publications = stub(
      fixture.server,
      "setViewSelection",
      async () => {
        await fixture.runtime.editWithRetry((tx) =>
          fixture.input.withTx(tx).set(7)
        );
        return true;
      },
    );
    await publish();
    const previous = fixture.publications.calls.at(-1)!.args[2].producers?.[0]
      .basis;
    fixture.interest.attached = false;
    const before = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls).toHaveLength(before);
    fixture.interest.attached = true;
    await publish();
    expect(fixture.publications.calls).toHaveLength(2);
    expect(fixture.publications.calls.at(-1)!.args[2].producers?.[0].basis).not
      .toEqual(previous);
  });

  describe("what it keeps of a view", () => {
    const kept = () => {
      const { walkedViews, publishedViews } =
        fixture.publisher.accessForTestingOnly;
      return { walkedViews, publishedViews };
    };

    it("keeps a walk and a selection for a view whose session is attached", async () => {
      await publish();
      expect(kept()).toEqual({ walkedViews: 1, publishedViews: 1 });
    });

    it("keeps no walk, and the selection, for a view whose session detached before a publish", async () => {
      await publish();
      fixture.interest.attached = false;
      const before = fixture.reads.calls.length;
      await publish();
      expect(kept()).toEqual({ walkedViews: 0, publishedViews: 1 });
      expect(fixture.reads.calls).toHaveLength(before);
    });

    it("walks a reattached view again and publishes nothing for a plan that did not change", async () => {
      await publish();
      fixture.interest.attached = false;
      await publish();
      fixture.interest.attached = true;
      const before = fixture.reads.calls.length;
      await publish();
      expect(fixture.reads.calls.length).toBeGreaterThan(before);
      expect(fixture.publications.calls).toHaveLength(1);
      expect(kept()).toEqual({ walkedViews: 1, publishedViews: 1 });
    });

    it("publishes a reattached view's plan for what changed in its UI while it was detached", async () => {
      await publish();
      fixture.interest.attached = false;
      await publish();
      await fixture.runtime.editWithRetry((tx) =>
        fixture.root.withTx(tx).set({
          $UI: {
            type: "vnode",
            name: "div",
            props: {},
            children: [fixture.output, fixture.hidden],
          },
        })
      );
      fixture.interest.attached = true;
      await publish();
      expect(fixture.publications.calls).toHaveLength(2);
      const delivered = fixture.publications.calls.at(-1)!.args[2].delivery
        .flatMap((query) => query.roots.map((root) => root.id));
      expect(delivered).toContain(fixture.hidden.getAsNormalizedFullLink().id);
    });

    describe("releaseSession()", () => {
      it("drops the walk, and keeps the selection, of the session's view", async () => {
        await publish();
        fixture.publisher.releaseSession(fixture.interest.handle.sessionId);
        expect(kept()).toEqual({ walkedViews: 0, publishedViews: 1 });
      });

      it("leaves the walk of another session's view", async () => {
        const other: SessionViewInterest = {
          ...fixture.interest,
          handle: {
            ...fixture.interest.handle,
            sessionId: "other viewer",
            sessionEpoch: "other session",
          },
        };
        fixture.interests.restore();
        fixture.interests = stub(
          fixture.server,
          "viewInterestsForSpace",
          () => [fixture.interest, other],
        );
        await publish();
        expect(kept()).toEqual({ walkedViews: 2, publishedViews: 2 });
        fixture.publisher.releaseSession("other viewer");
        expect(kept()).toEqual({ walkedViews: 1, publishedViews: 2 });
        // The session that stayed is not walked again.
        fixture.interests.restore();
        fixture.interests = stub(
          fixture.server,
          "viewInterestsForSpace",
          () => [fixture.interest, { ...other, attached: false }],
        );
        const before = fixture.reads.calls.length;
        await publish();
        expect(fixture.reads.calls).toHaveLength(before);
      });

      it("leaves no walk behind a plan that was reading the session's views as it was released", async () => {
        // The plan reads the server's list, which still calls the session
        // attached, while the session detaches.
        fixture.interests.restore();
        fixture.interests = stub(
          fixture.server,
          "viewInterestsForSpace",
          () => {
            fixture.publisher.releaseSession(
              fixture.interest.handle.sessionId,
            );
            return [fixture.interest];
          },
        );
        await publish();
        expect(kept().walkedViews).toBe(0);
      });

      describe("while a plan for two sessions viewing the same roots is under way", () => {
        const withChild = async () => {
          await fixture.runtime.editWithRetry((tx) =>
            fixture.root.withTx(tx).set({
              $UI: {
                type: "vnode",
                name: "div",
                props: {},
                children: [fixture.output, fixture.hidden],
              },
            })
          );
        };
        const other = (): SessionViewInterest => ({
          ...fixture.interest,
          handle: {
            ...fixture.interest.handle,
            sessionId: "other viewer",
            sessionEpoch: "other session",
          },
        });

        /** Whether the selection last published for `sessionId` delivers the
         * document the UI gained. */
        const deliversChild = (sessionId: string) =>
          fixture.publications.calls.findLast((call) =>
            call.args[1].sessionId === sessionId
          )!.args[2].delivery.flatMap((query) =>
            query.roots.map((root) => root.id)
          ).includes(fixture.hidden.getAsNormalizedFullLink().id);

        /** Plans both sessions, running `during` while the first session's
         * selection is being installed, which `accepted` says the server
         * takes or refuses. */
        const planBoth = async (
          during: () => Promise<void>,
          accepted = true,
        ) => {
          const second = other();
          fixture.interests.restore();
          fixture.interests = stub(
            fixture.server,
            "viewInterestsForSpace",
            () => [fixture.interest, second],
          );
          fixture.publications.restore();
          let first = true;
          fixture.publications = stub(
            fixture.server,
            "setViewSelection",
            async () => {
              if (!first) return true;
              first = false;
              await during();
              return accepted;
            },
          );
          await publish();
        };

        it("plans the session that stays over what the UI gained while the other was released", async () => {
          await planBoth(async () => {
            fixture.publisher.releaseSession("viewer");
            await withChild();
          });
          expect(deliversChild("other viewer")).toBe(true);
          expect(kept().walkedViews).toBe(1);
        });

        it("plans the second session over what the UI gained while the server refused the first one's selection", async () => {
          await planBoth(withChild, false);
          expect(deliversChild("other viewer")).toBe(true);
        });

        it("plans a third session over what the UI gained after the server refused the first one's selection", async () => {
          const second = other();
          const third: SessionViewInterest = {
            ...fixture.interest,
            handle: {
              ...fixture.interest.handle,
              sessionId: "third viewer",
              sessionEpoch: "third session",
            },
          };
          fixture.interests.restore();
          fixture.interests = stub(
            fixture.server,
            "viewInterestsForSpace",
            () => [fixture.interest, second, third],
          );
          fixture.publications.restore();
          let installs = 0;
          fixture.publications = stub(
            fixture.server,
            "setViewSelection",
            async () => {
              installs += 1;
              // The first session's selection is refused, and the UI gains
              // a child while the second one's is being installed.
              if (installs === 1) return false;
              if (installs === 2) await withChild();
              return true;
            },
          );
          await publish();
          expect(deliversChild("third viewer")).toBe(true);
        });

        it("keeps the walk of a session that was released and came back before the plan ended", async () => {
          await planBoth(() => {
            fixture.publisher.releaseSession("viewer");
            fixture.publisher.retainSession("viewer");
            return Promise.resolve();
          });
          expect(kept().walkedViews).toBe(2);
          const before = fixture.reads.calls.length;
          await publish();
          expect(fixture.reads.calls).toHaveLength(before);
        });
      });

      it("leaves the session's view to be walked again, and nothing published for a plan that did not change", async () => {
        await publish();
        fixture.publisher.releaseSession(fixture.interest.handle.sessionId);
        const before = fixture.reads.calls.length;
        await publish();
        expect(fixture.reads.calls.length).toBeGreaterThan(before);
        expect(fixture.publications.calls).toHaveLength(1);
        expect(kept()).toEqual({ walkedViews: 1, publishedViews: 1 });
      });

      it("leaves the session's view to publish what changed in its UI after the release", async () => {
        await publish();
        fixture.publisher.releaseSession(fixture.interest.handle.sessionId);
        await fixture.runtime.editWithRetry((tx) =>
          fixture.root.withTx(tx).set({
            $UI: {
              type: "vnode",
              name: "div",
              props: {},
              children: [fixture.output, fixture.hidden],
            },
          })
        );
        await publish();
        expect(fixture.publications.calls).toHaveLength(2);
        const delivered = fixture.publications.calls.at(-1)!.args[2].delivery
          .flatMap((query) => query.roots.map((root) => root.id));
        expect(delivered).toContain(
          fixture.hidden.getAsNormalizedFullLink().id,
        );
      });
    });
  });

  it("does not cache a selection the memory server rejected", async () => {
    fixture.publications.restore();
    let accepted = false;
    fixture.publications = stub(
      fixture.server,
      "setViewSelection",
      () => Promise.resolve(accepted),
    );
    await publish();
    accepted = true;
    await publish();
    expect(fixture.publications.calls).toHaveLength(2);
    await publish();
    expect(fixture.publications.calls).toHaveLength(2);
  });

  it("keeps a planned view's selection through a cut wave and plans it at the quiescent one", async () => {
    await publish();
    await fixture.runtime.editWithRetry((tx) =>
      fixture.output.withTx(tx).set(6)
    );
    // The visible value changed; a wave the deadline cut leaves the published
    // selection standing, reading nothing.
    const cut = fixture.reads.calls.length;
    await fixture.publisher.publish(fixture.runtime, fixture.server, space, {
      quiescent: false,
    });
    expect(fixture.reads.calls.length - cut).toBe(0);
    expect(fixture.publications.calls).toHaveLength(1);
    const quiet = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls.length - quiet).toBeGreaterThan(1);
    expect(fixture.publications.calls).toHaveLength(2);
  });

  describe("a `read` view", () => {
    const asReadView = () => {
      fixture.interest.view = { ...fixture.interest.view, mode: "read" };
    };

    it("publishes nothing until the settlement reports nothing owed", async () => {
      asReadView();

      await publish();

      expect(fixture.publications.calls).toHaveLength(0);
    });

    it("publishes a selection marked `settled` that delivers nothing, without walking the view", async () => {
      asReadView();
      const reads = fixture.reads.calls.length;

      await fixture.publisher.publish(fixture.runtime, fixture.server, space, {
        settled: () => true,
      });

      expect(fixture.reads.calls.length - reads).toBe(0);
      expect(fixture.publications.calls).toHaveLength(1);
      expect(fixture.publications.calls[0].args[2]).toEqual({
        generation: 1,
        settled: true,
        delivery: [],
        eligibleActions: [],
        pieces: [],
        inputs: [],
        producers: [],
      });
    });

    it("asks whether a view has settled with the list of views in hand", async () => {
      asReadView();
      const order: string[] = [];
      fixture.interests.restore();
      fixture.interests = stub(fixture.server, "viewInterestsForSpace", () => {
        order.push("listed");
        return [fixture.interest];
      });

      await fixture.publisher.publish(fixture.runtime, fixture.server, space, {
        settled: (handle) => {
          order.push(`asked about ${handle.viewId}`);
          return false;
        },
      });

      expect(order).toEqual(["listed", "asked about screen"]);
      expect(fixture.publications.calls).toHaveLength(0);
    });

    it("publishes once for a view however many settlements follow", async () => {
      asReadView();

      for (let settlement = 0; settlement < 3; settlement++) {
        await fixture.publisher.publish(
          fixture.runtime,
          fixture.server,
          space,
          { settled: () => true },
        );
      }

      expect(fixture.publications.calls).toHaveLength(1);
    });

    it("returns `false` for a settled view the server refuses the answer for", async () => {
      asReadView();
      fixture.publications.restore();
      fixture.publications = stub(
        fixture.server,
        "setViewSelection",
        () => Promise.resolve(false),
      );

      expect(
        await fixture.publisher.publish(
          fixture.runtime,
          fixture.server,
          space,
          { settled: () => true },
        ),
      ).toBe(false);
      expect(fixture.publications.calls).toHaveLength(1);
    });

    it("returns whether a view has not settled yet", async () => {
      asReadView();
      const publish = (settled: boolean) =>
        fixture.publisher.publish(fixture.runtime, fixture.server, space, {
          settled: () => settled,
        });

      expect(await publish(false)).toBe(true);
      expect(await publish(true)).toBe(false);
      expect(await publish(false)).toBe(false);
    });

    it("publishes for a view whose component contract differs from the server's", async () => {
      asReadView();
      fixture.interest.view.componentContractVersion = "another-build";

      await fixture.publisher.publish(fixture.runtime, fixture.server, space, {
        settled: () => true,
      });

      expect(fixture.publications.calls).toHaveLength(1);
    });
  });

  it("plans a view with no selection yet after a cut wave", async () => {
    await fixture.publisher.publish(fixture.runtime, fixture.server, space, {
      quiescent: false,
    });
    expect(fixture.publications.calls).toHaveLength(1);
    expect(fixture.publications.calls[0].args[2].producers?.[0].basis)
      .toBeDefined();
  });

  it("publishes the same selection to two sessions viewing the same snapshot", async () => {
    await publish();
    const one = fixture.reads.calls.length;
    const second: SessionViewInterest = {
      ...fixture.interest,
      handle: {
        ...fixture.interest.handle,
        sessionId: "other",
        sessionEpoch: "other-session",
      },
    };
    fixture.interests.restore();
    const interests = stub(
      fixture.server,
      "viewInterestsForSpace",
      () => [fixture.interest, second],
    );
    const publisher = new ViewPlanPublisher();
    try {
      await publisher.publish(fixture.runtime, fixture.server, space);
    } finally {
      publisher.dispose();
      interests.restore();
      fixture.interests = stub(
        fixture.server,
        "viewInterestsForSpace",
        () => [fixture.interest],
      );
    }
    // The second session adds its registration metadata read and no UI walk:
    // the walk read no scoped document, so the first session's serves it.
    expect(fixture.reads.calls.length - one).toBe(one + 1);
    expect(fixture.publications.calls).toHaveLength(3);
    const [first, other] = fixture.publications.calls.slice(1).map((call) =>
      call.args[2]
    );
    expect(other.inputs).toEqual(first.inputs);
    expect(other.eligibleActions).toEqual(first.eligibleActions);
    expect(other.producers).toEqual(first.producers);
    expect(fixture.publications.calls[2].args[1].sessionId).toBe("other");
  });

  it("reuses an attached viewer's identity-free render on a later publication", async () => {
    const { runtime, root, output, hidden } = fixture;
    const alias = runtime.getCell(space, "visible reference", undefined);
    await runtime.editWithRetry((tx) => {
      alias.withTx(tx).setRaw(output.getAsLink());
      root.withTx(tx).set({
        type: "vnode",
        name: "div",
        props: {},
        children: [alias],
      });
    });
    await publish();
    const walked = () =>
      fixture.links.calls.filter(({ args }) => args[1] === rendererVDOMSchema)
        .length;
    const first = walked();
    expect(first).toBeGreaterThan(0);
    fixture.views.push({
      ...fixture.interest,
      handle: {
        ...fixture.interest.handle,
        sessionId: "later",
        sessionEpoch: "later",
      },
    });
    await publish();
    expect(walked()).toBe(first);
    expect(fixture.publications.calls).toHaveLength(2);
    expect(fixture.publications.calls[1].args[2]).toEqual(
      fixture.publications.calls[0].args[2],
    );

    fixture.publisher.releaseSession(fixture.interest.handle.sessionId);
    fixture.views.shift();
    await runtime.editWithRetry((tx) =>
      alias.withTx(tx).setRaw(hidden.getAsLink())
    );
    await publish();
    const changed = fixture.publications.calls.at(-1)!.args[2];
    expect(changed.inputs?.map(({ id }) => id)).toContain(
      hidden.getAsNormalizedFullLink().id,
    );
    const fresh = new ViewPlanPublisher();
    try {
      await fresh.publish(runtime, fixture.server, space);
      expect(fixture.publications.calls.at(-1)!.args[2]).toEqual(changed);
    } finally {
      fresh.dispose();
    }
  });

  for (const scope of ["user", "session"] as const) {
    it(`shares a visible cell while resolving a ${scope}-scoped branch for each viewer`, async () => {
      const { runtime, interest, root, output, hidden } = fixture;
      const common = runtime.getCell(space, "shared child", undefined);
      const other = {
        ...interest,
        principal: scope === "session"
          ? interest.principal
          : (await Identity.fromPassphrase("another viewer")).did(),
        handle: {
          ...interest.handle,
          sessionId: "other",
          sessionEpoch: "other",
        },
      };
      const branch = runtime.getCell(
        space,
        "view branch",
        undefined,
        undefined,
        scope,
      );
      await runtime.editWithRetry((tx) => {
        common.withTx(tx).set("visible to both");
        root.withTx(tx).set({
          type: "vnode",
          name: "div",
          props: {},
          children: [common, branch],
        });
      });
      const replica = runtime.storageManager.open(space)
        .replica as SpaceReplica;
      replica.accessForTestingOnly.applySessionSync({
        type: "sync",
        fromSeq: 0,
        toSeq: 1,
        removes: [],
        upserts: [interest, other].map((viewer, index) => ({
          branch: "",
          id: branch.getAsNormalizedFullLink().id,
          scope,
          scopeKey: resolveScopeKey(scope, {
            principal: viewer.principal,
            sessionId: viewer.handle.sessionId,
          }),
          seq: 1,
          doc: {
            value: {
              type: "vnode",
              name: "span",
              props: {},
              children: [(index === 0 ? output : hidden).getAsLink()],
            },
          },
        })),
      }, "integrate");
      await publish();
      const first = fixture.publications.calls.at(-1)!.args[2];
      expect(first.inputs?.map((item) => item.id)).toContain(
        output.getAsNormalizedFullLink().id,
      );
      expect(first.inputs?.map((item) => item.id)).not.toContain(
        hidden.getAsNormalizedFullLink().id,
      );
      const commonWalks = () =>
        fixture.links.calls.filter(({ args }) =>
          args[1] === rendererVDOMSchema && isNormalizedFullLink(args[0]) &&
          args[0].id === common.getAsNormalizedFullLink().id
        ).length;
      expect(commonWalks()).toBe(1);
      fixture.views.push(other);
      await publish();
      const second = fixture.publications.calls.at(-1)!.args[2];
      expect(commonWalks()).toBe(1);
      expect(second.inputs?.map((item) => item.id)).toContain(
        hidden.getAsNormalizedFullLink().id,
      );
      expect(second.inputs?.map((item) => item.id)).not.toContain(
        output.getAsNormalizedFullLink().id,
      );
      fixture.views.shift();
      const fresh = new ViewPlanPublisher();
      try {
        await fresh.publish(runtime, fixture.server, space);
        expect(fixture.publications.calls.at(-1)!.args[2]).toEqual(second);
      } finally {
        fresh.dispose();
      }

      fixture.publisher.releaseSession(interest.handle.sessionId);
      await runtime.editWithRetry((tx) =>
        common.withTx(tx).set({
          type: "vnode",
          name: "span",
          props: {},
          children: [output],
        })
      );
      await publish();
      expect(
        fixture.publications.calls.at(-1)!.args[2].inputs?.map((item) =>
          item.id
        ),
      )
        .toContain(output.getAsNormalizedFullLink().id);
    });
  }

  it("walks the UI again for a second session once publishing the first one's selection changed what the walk read", async () => {
    // Publishing a selection yields to the runtime, and a walk shared with
    // another session serves only while nothing it read has changed.
    const second: SessionViewInterest = {
      ...fixture.interest,
      handle: {
        ...fixture.interest.handle,
        sessionId: "other",
        sessionEpoch: "other-session",
      },
    };
    fixture.interests.restore();
    fixture.interests = stub(
      fixture.server,
      "viewInterestsForSpace",
      () => [fixture.interest, second],
    );
    fixture.publications.restore();
    let published = 0;
    fixture.publications = stub(
      fixture.server,
      "setViewSelection",
      async () => {
        if (published++ === 0) {
          await fixture.runtime.editWithRetry((tx) =>
            fixture.root.withTx(tx).set({
              $UI: {
                type: "vnode",
                name: "div",
                props: {},
                children: [fixture.hidden],
              },
            })
          );
        }
        return true;
      },
    );
    await publish();
    const hidden = fixture.hidden.getAsNormalizedFullLink().id;
    const [first, other] = fixture.publications.calls.map((call) =>
      call.args[2].inputs?.map((input) => input.id)
    );
    expect(first).not.toContain(hidden);
    expect(other).toContain(hidden);
  });

  it("re-walks changed visible values and new view lifetimes", async () => {
    await publish();
    await fixture.runtime.editWithRetry((tx) =>
      fixture.output.withTx(tx).set(6)
    );
    const before = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls.length - before).toBeGreaterThan(1);
    fixture.interest.handle = {
      ...fixture.interest.handle,
      viewEpoch: "replacement",
    };
    const replaced = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls.length - replaced).toBeGreaterThan(1);
    expect(fixture.publications.calls).toHaveLength(3);
  });
  it("publishes a handler's first observation before the initial consumer snapshot", async () => {
    fixture.observations.restore();
    const stream = fixture.runtime.getCell<unknown>(space, "first event", {
      asCell: ["stream"],
    });
    const handler: EventHandler = Object.assign(() => {}, {
      viewPiece: fixture.root.getAsNormalizedFullLink(),
      viewNodeId: "first-handler",
    });
    const cancel = fixture.runtime.scheduler.addEventHandler(
      handler,
      stream.getAsNormalizedFullLink(),
    );
    try {
      await fixture.runtime.editWithRetry((tx) => {
        fixture.root.withTx(tx).set({
          $UI: {
            type: "vnode",
            name: "button",
            props: { onClick: stream },
            children: [fixture.output],
          },
        });
      });
      fixture.runtime.scheduler.recordViewHandlerLog(handler, {
        principal: signer.did(),
        sessionId: "viewer",
      }, {
        reads: [toMemorySpaceAddress(fixture.hidden.getAsNormalizedFullLink())],
        shallowReads: [],
        writes: [],
      });
      await publish();
      expect(fixture.publications.calls.at(-1)!.args[2].eligibleActions)
        .toContain("first-handler");
      expect(
        fixture.publications.calls.at(-1)!.args[2].inputs?.map((input) =>
          input.id
        ),
      )
        .toContain(fixture.hidden.getAsNormalizedFullLink().id);
    } finally {
      cancel();
      fixture.observations = stub(
        fixture.runtime.scheduler,
        "viewExecutionNodes",
        () => fixture.nodes,
      );
    }
  });

  it("selects each guarded handler's observations and prunes them after viewer departure", async () => {
    fixture.observations.restore();
    const stream = fixture.runtime.getCell<unknown>(space, "guarded event", {
      asCell: ["stream"],
    });
    const choice = fixture.runtime.getCell<string>(space, "selected handler", {
      type: "string",
    });
    const actor = { principal: signer.did(), sessionId: "viewer" };
    const makeHandler = (key: string): EventHandler =>
      Object.assign(() => {}, {
        viewPiece: fixture.root.getAsNormalizedFullLink(),
        viewNodeId: "same-node-index",
        implementationSelection: {
          key,
          matches: (tx: Parameters<EventHandler>[0]) =>
            choice.withTx(tx).get() === key,
        },
      });
    const first = makeHandler("first");
    const second = makeHandler("second");
    const cancels = [first, second].map((handler) =>
      fixture.runtime.scheduler.addEventHandler(
        handler,
        stream.getAsNormalizedFullLink(),
      )
    );
    try {
      await fixture.runtime.editWithRetry((tx) => {
        choice.withTx(tx).set("first");
        fixture.root.withTx(tx).set({
          $UI: {
            type: "vnode",
            name: "button",
            props: { onClick: stream },
            children: [fixture.output],
          },
        });
      });
      fixture.runtime.scheduler.setViewConsumers(space, [actor]);
      for (
        const [handler, cell] of [[first, fixture.hidden], [
          second,
          fixture.input,
        ]] as const
      ) {
        fixture.runtime.scheduler.recordViewHandlerLog(handler, actor, {
          reads: [toMemorySpaceAddress(cell.getAsNormalizedFullLink())],
          shallowReads: [],
          writes: [],
        });
      }
      await publish();
      const inputs = () =>
        fixture.publications.calls.at(-1)!.args[2].inputs?.map((input) =>
          input.id
        );
      expect(fixture.publications.calls.at(-1)!.args[2].eligibleActions)
        .toContain("same-node-index");
      expect(inputs()).toContain(fixture.hidden.getAsNormalizedFullLink().id);
      expect(inputs()).not.toContain(
        fixture.input.getAsNormalizedFullLink().id,
      );
      await fixture.runtime.editWithRetry((tx) =>
        choice.withTx(tx).set("second")
      );
      await publish();
      expect(inputs()).toContain(fixture.input.getAsNormalizedFullLink().id);
      expect(inputs()).not.toContain(
        fixture.hidden.getAsNormalizedFullLink().id,
      );
      await fixture.runtime.editWithRetry((tx) =>
        choice.withTx(tx).set("neither")
      );
      await publish();
      expect(fixture.publications.calls.at(-1)!.args[2].eligibleActions).not
        .toContain("same-node-index");
      expect(inputs()).not.toContain(
        fixture.input.getAsNormalizedFullLink().id,
      );
      expect(inputs()).not.toContain(
        fixture.hidden.getAsNormalizedFullLink().id,
      );
      fixture.runtime.scheduler.setViewConsumers(space, []);
      fixture.runtime.scheduler.setViewConsumers(space, [actor]);
      await publish();
      expect(fixture.publications.calls.at(-1)!.args[2].eligibleActions).not
        .toContain("same-node-index");
      await fixture.runtime.editWithRetry((tx) =>
        choice.withTx(tx).set("first")
      );
      await publish();
      expect(fixture.publications.calls.at(-1)!.args[2].eligibleActions).not
        .toContain("same-node-index");
    } finally {
      for (const cancel of cancels) cancel();
      fixture.observations = stub(
        fixture.runtime.scheduler,
        "viewExecutionNodes",
        () => fixture.nodes,
      );
    }
  });

  it("replaces an argument root when only its metadata link changes", async () => {
    const first = fixture.runtime.getCell(space, "first argument", undefined);
    const second = fixture.runtime.getCell(space, "second argument", undefined);
    await fixture.runtime.editWithRetry((tx) => {
      first.withTx(tx).set({ count: 1 });
      second.withTx(tx).set({ count: 2 });
      fixture.root.withTx(tx).set({
        $UI: {
          type: "vnode",
          name: "div",
          props: {},
          children: [fixture.output, {
            type: "vnode",
            name: "cf-input",
            props: { $value: fixture.input },
            children: [],
          }],
        },
      });
      fixture.root.withTx(tx).setMetaRaw(
        "argument",
        first.getAsLink(),
        rawMetaWriteAuthorization,
      );
    });
    await publish();
    const inputs = () =>
      fixture.publications.calls.at(-1)!.args[2].inputs?.map((input) =>
        input.id
      );
    expect(inputs()).toContain(first.getAsNormalizedFullLink().id);
    expect(inputs()).not.toContain(second.getAsNormalizedFullLink().id);
    await fixture.runtime.editWithRetry((tx) => {
      fixture.root.withTx(tx).setMetaRaw(
        "argument",
        second.getAsLink(),
        rawMetaWriteAuthorization,
      );
    });
    await publish();
    expect(inputs()).toContain(second.getAsNormalizedFullLink().id);
    expect(inputs()).not.toContain(first.getAsNormalizedFullLink().id);
  });

  it("leaves unsupported component contracts and anonymous views unplanned", async () => {
    fixture.interest.view.componentContractVersion = "unsupported";
    await publish();
    expect(fixture.publications.calls).toHaveLength(0);
    expect(fixture.observations.calls).toHaveLength(0);
    fixture.interest.view.componentContractVersion =
      COMPONENT_READ_CONTRACT_VERSION;
    fixture.interest.principal = undefined;
    await publish();
    expect(fixture.publications.calls).toHaveLength(0);
    expect(fixture.observations.calls).toHaveLength(0);
  });

  it("retains a published selection when new observations have the same values", async () => {
    await publish();
    fixture.nodes[0].log = { ...fixture.nodes[0].log };
    await publish();
    expect(fixture.observations.calls).toHaveLength(2);
    expect(fixture.publications.calls).toHaveLength(1);
  });

  it("withdraws a failed selection and rebuilds it after observations recover", async () => {
    await publish();
    const original = fixture.publications.calls[0].args[2];
    fixture.observations.restore();
    fixture.observations = stub(
      fixture.runtime.scheduler,
      "viewExecutionNodes",
      () => {
        throw new Error("Observation unavailable");
      },
    );
    await publish();
    expect(fixture.publications.calls.at(-1)!.args[2]).toEqual({
      generation: 1,
      delivery: [],
      eligibleActions: [],
      pieces: [],
      inputs: [],
      producers: [],
    });
    fixture.observations.restore();
    fixture.observations = stub(
      fixture.runtime.scheduler,
      "viewExecutionNodes",
      () => fixture.nodes,
    );
    const reads = fixture.reads.calls.length;
    await publish();
    expect(fixture.reads.calls.length).toBeGreaterThan(reads);
    expect(fixture.publications.calls).toHaveLength(3);
    expect(fixture.publications.calls.at(-1)!.args[2]).toEqual(original);
  });

  it("omits unobserved computations and handlers outside the selected space", async () => {
    fixture.observations.restore();
    const other = await Identity.fromPassphrase("other observation space");
    const stream = fixture.runtime.getCell(
      space,
      "unannotated handler",
      undefined,
    ).getAsNormalizedFullLink();
    const foreignStream = { ...stream, space: other.did() };
    const cancelOrdinary = fixture.runtime.scheduler.addEventHandler(
      () => {},
      stream,
    );
    const actor = { principal: signer.did(), sessionId: "viewer" };
    const foreignHandler: EventHandler = Object.assign(() => {}, {
      viewPiece: {
        ...fixture.root.getAsNormalizedFullLink(),
        space: other.did(),
      },
      viewNodeId: "foreign-handler",
    });
    const cancelForeign = fixture.runtime.scheduler.addEventHandler(
      foreignHandler,
      foreignStream,
    );
    fixture.runtime.scheduler.recordViewHandlerLog(foreignHandler, actor, {
      reads: [{
        ...toMemorySpaceAddress(fixture.input.getAsNormalizedFullLink()),
        space: other.did(),
      }],
      shallowReads: [],
      writes: [],
    });
    fixture.runtime.scheduler.register(Object.assign(() => {}, {
      viewPiece: fixture.root.getAsNormalizedFullLink(),
      viewNodeId: "unobserved",
      writes: [fixture.output.getAsNormalizedFullLink()],
    }));
    try {
      expect(
        fixture.runtime.scheduler.viewExecutionNodes(space, {
          principal: signer.did(),
          sessionId: "viewer",
        }),
      ).toEqual([]);
      expect(
        fixture.runtime.scheduler.viewExecutionNodes(other.did(), actor).map((
          node,
        ) => node.id),
      ).toEqual(["foreign-handler"]);
    } finally {
      cancelOrdinary();
      cancelForeign();
      fixture.observations = stub(
        fixture.runtime.scheduler,
        "viewExecutionNodes",
        () => fixture.nodes,
      );
    }
  });

  it("omits inline documents from delivered view inputs", async () => {
    const inline = fixture.runtime.getImmutableCell(space, "constant label");
    await fixture.runtime.editWithRetry((tx) =>
      fixture.root.withTx(tx).set({
        $UI: { type: "vnode", name: "div", props: {}, children: [inline] },
      })
    );
    await publish();
    const selection = fixture.publications.calls.at(-1)!.args[2];
    expect(selection.inputs?.map((input) => input.id)).toContain(
      fixture.root.getAsNormalizedFullLink().id,
    );
    expect(selection.inputs?.map((input) => input.id)).not.toContain(
      inline.getAsNormalizedFullLink().id,
    );
    expect(selection.eligibleActions).toEqual([]);
  });

  it("omits an inline argument from delivered view inputs", async () => {
    const inline = fixture.runtime.getImmutableCell(space, { count: 1 });
    await fixture.runtime.editWithRetry((tx) => {
      fixture.root.withTx(tx).set({
        $UI: {
          type: "vnode",
          name: "div",
          props: {},
          children: [fixture.output, {
            type: "vnode",
            name: "cf-input",
            props: { $value: fixture.input },
            children: [],
          }],
        },
      });
      fixture.root.withTx(tx).setMetaRaw(
        "argument",
        inline.getAsLink(),
        rawMetaWriteAuthorization,
      );
    });
    await publish();
    const selection = fixture.publications.calls.at(-1)!.args[2];
    expect(selection.inputs?.map((input) => input.id)).toContain(
      fixture.root.getAsNormalizedFullLink().id,
    );
    expect(selection.inputs?.map((input) => input.id)).not.toContain(
      inline.getAsNormalizedFullLink().id,
    );
  });

  it("fingerprints a producer's read of a document the replica does not hold", async () => {
    const absent = fixture.runtime.getCell<number>(space, "absent", {
      type: "number",
    });
    const [producer] = fixture.nodes;
    fixture.nodes[0] = {
      ...producer,
      log: {
        ...producer.log,
        reads: [
          ...producer.log.reads,
          toMemorySpaceAddress(absent.getAsNormalizedFullLink()),
        ],
      },
    };
    await publish();
    const selection = fixture.publications.calls.at(-1)!.args[2];
    const reads = selection.producers?.[0].basis?.reads ?? [];
    const fingerprintOf = (id: string) =>
      reads.find((read) => read.id === id)?.fingerprint;
    expect(fingerprintOf(absent.getAsNormalizedFullLink().id)).toBe(
      viewInputFingerprint(undefined, []),
    );
    expect(fingerprintOf(fixture.input.getAsNormalizedFullLink().id)).not
      .toBe(viewInputFingerprint(undefined, []));
  });
});
