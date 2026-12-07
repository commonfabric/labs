import { expect } from "@std/expect";

import { cfcAtom } from "@commonfabric/api/cfc";
import { Identity } from "@commonfabric/identity";
import { type Cell, Runtime } from "@commonfabric/runner";
import { createRenderConfidentialityResolver } from "@commonfabric/runner/cfc";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import {
  commitStandingShare,
  standingSheetCause,
} from "@commonfabric/runner/cfc/standing-share";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { clock } from "@commonfabric/test-support/fake-clock";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  SEED_ENVELOPE_SCHEMA_HASH,
  seedStoredEnvelope,
  writeSeedEnvelopeDoc,
} from "../../runner/test/cfc-seed-envelope.ts";
import type { VDomOp } from "../src/vdom-ops.ts";
import { WorkerReconciler } from "../src/worker/reconciler.ts";
import { valueCell } from "./value-cell.ts";
import type {
  RenderConfidentialityCeiling,
  WorkerVNode,
} from "../src/worker/types.ts";

const viewer = await Identity.fromPassphrase("worker reconciler shared from");
const pat = await Identity.fromPassphrase("worker reconciler shared from pat");
const sam = await Identity.fromPassphrase("worker reconciler shared from sam");
const me = viewer.did();
const loom = (await Identity.fromPassphrase(
  "worker reconciler shared from loom",
)).did();

describe("worker-reconciler-shared-from", () => {
  // A source is a standing share sheet the owner's host wrote into the loom
  // with `commitStandingShare()`, read by the viewer, a member of the loom.

  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let opened: Runtime[];
  let made = 0;

  beforeEach(() => {
    storageManager = StorageManager.emulate({ as: viewer });
    runtime = new Runtime({
      storageManager,
      apiUrl: new URL("http://localhost"),
    });
    opened = [runtime];
  });

  afterEach(async () => {
    await storageManager.synced();
    for (const each of opened) await each.dispose();
    await storageManager.close();
  });

  /** The sheet `owner`'s host shares into the loom, as the viewer holds it. */
  const sheetOf = async (owner: Identity): Promise<Cell<unknown>> => {
    const host = new Runtime({
      storageManager,
      apiUrl: new URL("http://localhost"),
      trustSnapshotProvider: () => ({
        id: owner.did(),
        actingPrincipal: owner.did(),
      }),
    });
    opened.push(host);
    await commitStandingShare(host, {
      space: loom,
      shareId: "calendar",
      value: { title: "Dentist" },
      sourceLabel: [cfcAtom.user(owner.did())],
    });
    await storageManager.synced();
    const cell = runtime.getCell<unknown>(
      loom,
      standingSheetCause(owner.did(), 0),
    );
    await cell.sync();
    return cell;
  };

  /**
   * A document that is no one's sheet, holding `value`, whose root carries
   * `integrity` and is readable by the loom, at `cause` or an address of its
   * own.
   */
  const stored = async (
    value: unknown,
    integrity: readonly unknown[],
    cause: unknown = `shared-from ${made++}`,
  ): Promise<Cell<unknown>> => {
    const tx = runtime.edit();
    writeSeedEnvelopeDoc(tx, loom);
    const cell = runtime.getCell<unknown>(loom, cause, undefined, tx);
    seedStoredEnvelope(tx, {
      space: loom,
      id: cell.getAsNormalizedFullLink().id!,
      type: "application/json",
      path: [],
    }, {
      value,
      cfc: {
        version: 1,
        schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
        labelMap: {
          version: 1,
          entries: [{
            path: [],
            label: { confidentiality: [cfcAtom.space(loom)], integrity },
          }],
        },
      },
    } as never);
    expect((await tx.commit().settled).error).toBeUndefined();
    return cell;
  };

  /** A profile whose root says it represents `principal`. */
  const profileOf = (principal: Identity) =>
    stored({ name: "A name" }, [{
      kind: "represents-principal",
      subject: principal.did(),
    }]);

  /**
   * Mounts a view stored in `space`, the loom unless given, that holds a
   * `cf-shared-from` with `props`, a record or a cell holding one, under
   * `ceiling` and, unless `member` is false, the exchange rules of a
   * display whose viewer reads the loom. Returns what the element is told
   * last, every state it was told, and the way to settle and unmount.
   */
  const mounted = async (
    props: Record<string, unknown> | Cell<unknown>,
    options: {
      ceiling?: RenderConfidentialityCeiling;
      member?: boolean;
      space?: typeof loom;
    } = {},
  ) => {
    const ops: VDomOp[] = [];
    const tree: WorkerVNode = {
      type: "vnode",
      name: "div",
      props: {},
      children: [{
        type: "vnode",
        name: "cf-shared-from",
        props: props as WorkerVNode["props"],
        children: [],
      }],
    };
    const cancel = new WorkerReconciler({
      onOps: (emitted) => {
        for (const op of emitted) ops.push(op);
      },
      renderConfidentialityCeiling: options.ceiling ??
        defaultDisplayCeiling(me),
      resolveRenderConfidentiality: createRenderConfidentialityResolver({
        actingPrincipal: me,
        memberSpaces: options.member === false ? [] : [loom],
      }),
    }).mount(valueCell(runtime, options.space ?? loom, tree).cell);
    await clock.settle();
    const values = (key: string) =>
      ops.flatMap((op) =>
        op.op === "set-prop" && op.key === key ? [op.value] : []
      );
    return {
      cancel,
      settle: () => clock.settle(),
      state: () => values("shareState").at(-1),
      profile: () => values("profileVerified").at(-1),
      states: () => values("shareState"),
      removals: () =>
        ops.flatMap((op) => op.op === "remove-prop" ? [op.key] : []),
      plainProps: (key: string) => values(key),
    };
  };

  /** What a `cf-shared-from` with `props` is told last, once settled. */
  const told = async (
    props: Record<string, unknown> | Cell<unknown>,
    options?: Parameters<typeof mounted>[1],
  ) => {
    const view = await mounted(props, options);
    view.cancel();
    return { state: view.state(), profile: view.profile() };
  };

  it("tells the element `theirs` for another person's sheet", async () => {
    expect((await told({ $source: await sheetOf(pat) })).state).toBe("theirs");
  });

  it("tells the element `mine` for the viewer's own sheet", async () => {
    expect((await told({ $source: await sheetOf(viewer) })).state).toBe(
      "mine",
    );
  });

  it("tells the element `theirs` for one share inside another person's sheet", async () => {
    const share = (await sheetOf(pat)).key("shares").key("calendar");

    expect((await told({ $source: share })).state).toBe("theirs");
  });

  describe("tells the element `unverified`", () => {
    it("for a document that says a person authored it and is not their sheet", async () => {
      const authored = await stored({ title: "Dentist" }, [{
        kind: "authored-by",
        subject: pat.did(),
      }]);

      expect(await told({ $source: authored })).toEqual({
        state: "unverified",
        profile: false,
      });
    });

    it("for a document at a person's sheet address that says they authored it and carries no writer's lock", async () => {
      const squatted = await stored(
        { owner: pat.did(), shares: {} },
        [{ kind: "authored-by", subject: pat.did() }],
        standingSheetCause(pat.did(), 0),
      );

      expect((await told({ $source: squatted })).state).toBe("unverified");
    });

    it("for a document that names an owner in a field and carries no label", async () => {
      const tx = runtime.edit();
      const plain = runtime.getCell<unknown>(loom, "plain", undefined, tx);
      plain.set({ owner: pat.did(), authoredBy: pat.did() });
      expect((await tx.commit().settled).error).toBeUndefined();

      expect((await told({ $source: plain })).state).toBe("unverified");
    });

    it("with no source", async () => {
      expect((await told({})).state).toBe("unverified");
    });

    it("where the ceiling names no person, or two", async () => {
      const source = await sheetOf(pat);

      for (
        const atoms of [[], [cfcAtom.user(me), cfcAtom.user(pat.did())]]
      ) {
        expect(
          (await told({ $source: source }, {
            ceiling: { atoms, caveatKinds: [] },
          })).state,
        ).toBe("unverified");
      }
    });

    it("for a sheet in a space other than the one the view was mounted from", async () => {
      expect(
        (await told({ $source: await sheetOf(pat) }, { space: me })).state,
      ).toBe("unverified");
    });

    it("for a sheet in the loom, shown by a view fragment stored in the loom, inside a view mounted from another space", async () => {
      const fragment = valueCell(runtime, loom, {
        type: "vnode",
        name: "cf-shared-from",
        props: { $source: await sheetOf(pat) },
        children: [],
      });
      const ops: VDomOp[] = [];
      const cancel = new WorkerReconciler({
        onOps: (emitted) => {
          for (const op of emitted) ops.push(op);
        },
        renderConfidentialityCeiling: defaultDisplayCeiling(me),
        resolveRenderConfidentiality: createRenderConfidentialityResolver({
          actingPrincipal: me,
          memberSpaces: [loom],
        }),
      }).mount(
        valueCell(runtime, me, {
          type: "vnode",
          name: "div",
          props: {},
          children: [fragment.cell],
        }).cell,
      );
      await clock.settle();
      cancel();

      expect(
        ops.flatMap((op) =>
          op.op === "set-prop" && op.key === "shareState" ? [op.value] : []
        ),
      ).toEqual(["unverified"]);
    });

    it("for a sheet in a loom the viewer does not read", async () => {
      expect(
        (await told({ $source: await sheetOf(pat) }, { member: false })).state,
      ).toBe("unverified");
    });
  });

  describe("the profile", () => {
    it("is verified when its label says it represents the sheet's owner", async () => {
      expect(
        (await told({
          $source: await sheetOf(pat),
          $profile: await profileOf(pat),
        })).profile,
      ).toBe(true);
    });

    it("is not verified when its label says it represents someone else", async () => {
      expect(
        (await told({
          $source: await sheetOf(pat),
          $profile: await profileOf(sam),
        })).profile,
      ).toBe(false);
    });

    it("is not verified when it carries no label, whatever it says its name is", async () => {
      const tx = runtime.edit();
      const plain = runtime.getCell<unknown>(loom, "profile", undefined, tx);
      plain.set({ name: "Pat", did: pat.did() });
      expect((await tx.commit().settled).error).toBeUndefined();

      expect(
        (await told({ $source: await sheetOf(pat), $profile: plain })).profile,
      ).toBe(false);
    });
  });

  describe("an element whose props are a cell", () => {
    /** A cell holding `props`, and the way to replace what it holds. */
    const propsCell = async (props: Record<string, unknown>) => {
      const cell = runtime.getCell<unknown>(loom, `props ${made++}`);
      const write = async (next: Record<string, unknown>) => {
        const tx = runtime.edit();
        cell.withTx(tx).set(next);
        expect((await tx.commit().settled).error).toBeUndefined();
      };
      await write(props);
      return { cell, write };
    };

    it("is told the profile is not verified once the props name another person's profile", async () => {
      const source = await sheetOf(pat);
      const props = await propsCell({
        $source: source,
        $profile: await profileOf(pat),
      });
      const view = await mounted(props.cell);
      expect(view.profile()).toBe(true);

      await props.write({ $source: source, $profile: await profileOf(sam) });
      await view.settle();
      view.cancel();

      expect(view.profile()).toBe(false);
    });

    it("is told `unverified` once the props name a source that is no sheet", async () => {
      const props = await propsCell({ $source: await sheetOf(pat) });
      const view = await mounted(props.cell);
      expect(view.state()).toBe("theirs");

      await props.write({ $source: await stored({ title: "x" }, []) });
      await view.settle();
      view.cancel();

      expect(view.state()).toBe("unverified");
    });
  });

  it("drops a verdict a view sets on the element", async () => {
    const view = await mounted({
      $source: await stored({ owner: pat.did() }, []),
      shareState: "theirs",
      profileVerified: true,
      "share-state": "mine",
    });
    view.cancel();

    expect(view.states()).toEqual(["unverified"]);
    expect(view.profile()).toBe(false);
  });

  it("drops a view's removal of a verdict, and passes its removal of another prop", async () => {
    const source = await sheetOf(pat);
    const props = runtime.getCell<unknown>(loom, "removal props");
    const write = async (next: Record<string, unknown>) => {
      const tx = runtime.edit();
      props.withTx(tx).set(next);
      expect((await tx.commit().settled).error).toBeUndefined();
    };
    await write({ $source: source, shareState: "mine", density: "row" });
    const view = await mounted(props);

    await write({ $source: source });
    await view.settle();
    view.cancel();

    expect(view.removals()).toEqual(["density"]);
    expect(view.state()).toBe("theirs");
  });

  it("drops a plain `profile` prop beside the profile it is bound to", async () => {
    const view = await mounted({
      $source: await sheetOf(pat),
      $profile: await profileOf(pat),
      profile: { name: "Someone else" },
    });
    view.cancel();

    expect(view.profile()).toBe(true);
    expect(view.plainProps("profile")).toEqual([]);
  });
});
