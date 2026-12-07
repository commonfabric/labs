import { expect } from "@std/expect";

import { cfcAtom } from "@commonfabric/api/cfc";
import { Identity } from "@commonfabric/identity";
import { type Cell, Runtime } from "@commonfabric/runner";
import {
  addCfcDenialListener,
  type CfcConfClause,
  createRenderConfidentialityResolver,
} from "@commonfabric/runner/cfc";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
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
import { valueCell } from "./value-cell.ts";
import { WorkerReconciler } from "../src/worker/reconciler.ts";
import type {
  RenderConfidentialityCeiling,
  WorkerRenderNode,
  WorkerVNode,
} from "../src/worker/types.ts";

const viewer = await Identity.fromPassphrase("worker reconciler cfc shelf");
const me = viewer.did();
const NOT_PRIVATE = "Not shown: this part isn't private.";

/** A `name` element holding `children`, with `props`. */
const element = (
  name: string,
  children: readonly unknown[] = [],
  props: Record<string, unknown> = {},
): WorkerVNode => ({
  type: "vnode",
  name,
  props: props as WorkerVNode["props"],
  children: children as WorkerRenderNode[],
});

describe("worker-reconciler-cfc-shelf", () => {
  // The viewer is a reader of their own space, so `Space(me)` stands for a
  // space with other readers that the display's exchange rules resolve to the
  // viewer. Outside a Shelf every value below renders under the default
  // display ceiling; the first test is that control.

  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let cells: Record<
    "mine" | "released" | "plain" | "derived" | "spaceOnly" | "row",
    Cell<unknown>
  >;

  beforeEach(async () => {
    storageManager = StorageManager.emulate({ as: viewer });
    runtime = new Runtime({
      storageManager,
      apiUrl: new URL("http://localhost"),
    });
    const tx = runtime.edit();
    writeSeedEnvelopeDoc(tx, me);
    const labeled = (
      id: string,
      value: string,
      confidentiality: readonly CfcConfClause[],
    ) => {
      const cell = runtime.getCell<unknown>(me, id, undefined, tx);
      seedStoredEnvelope(tx, {
        space: me,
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
            entries: [{ path: [], label: { confidentiality } }],
          },
        },
      } as never);
      return cell;
    };
    const mine = labeled("mine", "my note", [cfcAtom.user(me)]);
    const plain = runtime.getCell<unknown>(me, "plain", undefined, tx);
    plain.set("no label");
    const row = runtime.getCell<unknown>(me, "row", undefined, tx);
    row.set({ title: "row title", note: mine });
    cells = {
      mine,
      plain,
      row,
      released: labeled("released", "released copy", [{
        anyOf: [cfcAtom.user(me), cfcAtom.space(me)],
      }]),
      derived: labeled("derived", "made from mine and the space's", [
        cfcAtom.user(me),
        cfcAtom.space(me),
      ]),
      spaceOnly: labeled("spaceOnly", "the space's", [cfcAtom.space(me)]),
    };
    expect((await tx.commit().settled).error).toBeUndefined();
  });

  afterEach(async () => {
    await runtime.dispose();
    await storageManager.close();
  });

  /**
   * Mounts `tree` under the viewer's default display ceiling, with the
   * exchange rules of a display run by `me`, and returns what was emitted
   * once it settles and the way to unmount it.
   */
  const mounted = async (
    tree: WorkerVNode,
    ceiling: RenderConfidentialityCeiling = defaultDisplayCeiling(me),
  ) => {
    const ops: VDomOp[] = [];
    const cancel = new WorkerReconciler({
      onOps: (emitted) => {
        for (const op of emitted) ops.push(op);
      },
      renderConfidentialityCeiling: ceiling,
      resolveRenderConfidentiality: createRenderConfidentialityResolver({
        actingPrincipal: me,
        memberSpaces: [me],
      }),
    }).mount(tree);
    await clock.settle();
    return {
      cancel,
      settle: () => clock.settle(),
      texts: () =>
        ops.flatMap((op) => op.op === "create-text" ? [op.text] : []),
      bindings: () =>
        ops.flatMap((op) => op.op === "set-binding" ? [op.propName] : []),
      props: (key: string) =>
        ops.flatMap((op) =>
          op.op === "set-prop" && op.key === key ? [op.value] : []
        ),
    };
  };

  /** The text `children` render as inside `name`. */
  const textsIn = async (name: string, children: readonly unknown[]) => {
    const view = await mounted(element(name, children));
    view.cancel();
    return view.texts();
  };

  it("renders every value outside a Shelf", async () => {
    expect(
      await textsIn("div", [
        cells.mine,
        cells.released,
        cells.plain,
        cells.derived,
        cells.spaceOnly,
        cells.row.key("title"),
      ]),
    ).toEqual([
      "my note",
      "released copy",
      "no label",
      "made from mine and the space's",
      "the space's",
      "row title",
    ]);
  });

  describe("inside a Shelf", () => {
    it("renders a value labeled for the viewer alone", async () => {
      expect(await textsIn("cf-shelf", [cells.mine])).toEqual(["my note"]);
    });

    it("renders a value whose label holds the viewer's clause beside another", async () => {
      expect(await textsIn("cf-shelf", [cells.derived])).toEqual([
        "made from mine and the space's",
      ]);
    });

    it("blocks a value the viewer or a space may read, which the display's exchange rules resolve to the viewer", async () => {
      expect(await textsIn("cf-shelf", [cells.released])).toEqual([
        NOT_PRIVATE,
      ]);
    });

    it("blocks a value labeled for a space the viewer reads", async () => {
      expect(await textsIn("cf-shelf", [cells.spaceOnly])).toEqual([
        NOT_PRIVATE,
      ]);
    });

    it("blocks a value with no label", async () => {
      expect(await textsIn("cf-shelf", [cells.plain])).toEqual([NOT_PRIVATE]);
    });

    it("renders a private value reached through a reference in a document with no label, and blocks that document's own field", async () => {
      expect(
        await textsIn("cf-shelf", [
          cells.row.key("note"),
          cells.row.key("title"),
        ]),
      ).toEqual(["my note", NOT_PRIVATE]);
    });

    it("withholds a prop whose value spans a private value and an unlabeled one", async () => {
      // The labels this read consumed are the private note's alone, which is
      // what a read of the note by itself consumes.

      const view = await mounted(
        element("cf-shelf", [element("cf-thing", [], { data: cells.row })]),
      );
      view.cancel();

      const outside = await mounted(
        element("div", [element("cf-thing", [], { data: cells.row })]),
      );
      outside.cancel();

      expect(view.props("data")).toEqual([]);
      expect(outside.props("data")).toHaveLength(1);
    });

    it("blocks everything where the ceiling names no person", async () => {
      const view = await mounted(element("cf-shelf", [cells.mine]), {
        atoms: [cfcAtom.personalSpace(me), me],
        caveatKinds: [],
      });
      view.cancel();

      expect(view.texts()).toEqual([NOT_PRIVATE]);
    });

    it("blocks an unlabeled list", async () => {
      const tx = runtime.edit();
      const list = runtime.getCell<unknown>(me, "list", undefined, tx);
      list.set(["anyone's"]);
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();

      expect(await textsIn("cf-shelf", [list])).toEqual([NOT_PRIVATE]);
    });

    it("blocks an unlabeled record", async () => {
      expect(await textsIn("cf-shelf", [cells.row])).toEqual([NOT_PRIVATE]);
    });

    it("blocks text at a `children` field of an unlabeled record", async () => {
      const tx = runtime.edit();
      const family = runtime.getCell<{ children: string[] }>(
        me,
        "family",
        undefined,
        tx,
      );
      family.set({ children: ["anyone's"] });
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();

      expect(
        await textsIn("cf-shelf", [family.key("children").key(0)]),
      ).toEqual([NOT_PRIVATE]);
    });

    it("blocks an unlabeled value in a Shelf whose tag is written in capitals", async () => {
      expect(await textsIn("CF-SHELF", [cells.plain])).toEqual([NOT_PRIVATE]);
    });

    for (const name of ["plain", "spaceOnly"] as const) {
      it(`withholds every prop of an element whose props are the ${name} cell`, async () => {
        const tx = runtime.edit();
        cells[name].withTx(tx).set({ title: "anyone's" });
        runtime.prepareTxForCommit(tx);
        expect((await tx.commit().settled).error).toBeUndefined();
        const thing: WorkerVNode = {
          type: "vnode",
          name: "cf-thing",
          props: cells[name] as WorkerVNode["props"],
          children: [],
        };

        const inside = await mounted(element("cf-shelf", [thing]));
        inside.cancel();
        const outside = await mounted(element("div", [thing]));
        outside.cancel();

        expect(inside.props("title")).toEqual([]);
        expect(outside.props("title")).toEqual(["anyone's"]);
      });
    }

    it("blocks a field of a private record that is stored as released to a space", async () => {
      const tx = runtime.edit();
      const record = runtime.getCell<unknown>(me, "record", undefined, tx);
      seedStoredEnvelope(tx, {
        space: me,
        id: record.getAsNormalizedFullLink().id!,
        type: "application/json",
        path: [],
      }, {
        value: { kept: "mine", released: "everyone's" },
        cfc: {
          version: 1,
          schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
          labelMap: {
            version: 1,
            entries: [
              { path: [], label: { confidentiality: [cfcAtom.user(me)] } },
              {
                path: ["released"],
                label: {
                  confidentiality: [{
                    anyOf: [cfcAtom.user(me), cfcAtom.space(me)],
                  }],
                },
              },
            ],
          },
        },
      } as never);
      expect((await tx.commit().settled).error).toBeUndefined();

      expect(
        await textsIn("cf-shelf", [record.key("kept"), record.key("released")]),
      ).toEqual(["mine", NOT_PRIVATE]);
      expect(
        (await mounted(
          element("cf-shelf", [element("cf-thing", [], { data: record })]),
        )).props("data"),
      ).toEqual([]);
    });

    it("renders literal text", async () => {
      expect(await textsIn("cf-shelf", ["Only you"])).toEqual(["Only you"]);
    });
  });

  describe("nesting", () => {
    it("blocks an unlabeled value in a Shelf inside a Shelf", async () => {
      expect(
        await textsIn("cf-shelf", [element("cf-shelf", [cells.plain])]),
      ).toEqual([NOT_PRIVATE]);
    });

    it("blocks a released value in a render boundary inside a Shelf that declassifies its clause", async () => {
      expect(
        await textsIn("cf-shelf", [
          element("cf-cfc-render-boundary", [cells.released], {
            declassifyConfidentiality: [{
              anyOf: [cfcAtom.user(me), cfcAtom.space(me)],
            }],
          }),
        ]),
      ).toEqual([NOT_PRIVATE]);
    });

    it("blocks an unlabeled value in a Shelf inside a render boundary", async () => {
      expect(
        await textsIn("cf-cfc-render-boundary", [
          element("cf-shelf", [cells.plain]),
        ]),
      ).toEqual([NOT_PRIVATE]);
    });
  });

  describe("a binding", () => {
    it("is set inside a Shelf to a cell labeled for the viewer alone", async () => {
      const view = await mounted(
        element("cf-shelf", [element("cf-input", [], { $value: cells.mine })]),
      );
      view.cancel();

      expect(view.bindings()).toEqual(["value"]);
    });

    for (const name of ["plain", "released", "spaceOnly"] as const) {
      it(`is withheld inside a Shelf from the ${name} cell, which it is set to outside one`, async () => {
        const input = element("cf-input", [], { $value: cells[name] });
        const inside = await mounted(element("cf-shelf", [input]));
        inside.cancel();
        const outside = await mounted(element("div", [input]));
        outside.cancel();

        expect(inside.bindings()).toEqual([]);
        expect(outside.bindings()).toEqual(["value"]);
      });
    }

    it("is withheld inside a Shelf from a private cell that holds a reference to an unlabeled one", async () => {
      const tx = runtime.edit();
      cells.mine.withTx(tx).set(cells.plain);
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();

      const view = await mounted(
        element("cf-shelf", [element("cf-input", [], { $value: cells.mine })]),
      );
      view.cancel();

      expect(view.bindings()).toEqual([]);
    });
  });

  describe("the Shelf mark", () => {
    it("holds the element's own binding to the viewer's audience", async () => {
      const marked = (cell: Cell<unknown>) =>
        element("div", [
          element("cf-input", [], { "shelf-mark": true, $value: cell }),
        ]);
      const mine = await mounted(marked(cells.mine));
      mine.cancel();
      const plain = await mounted(marked(cells.plain));
      plain.cancel();

      expect(mine.bindings()).toEqual(["value"]);
      expect(mine.props("shelfMark")).toEqual([true]);
      expect(plain.bindings()).toEqual([]);
      expect(plain.props("blockedInside")).toEqual([true]);
    });

    it("makes a Shelf of an element that takes it as a binding", async () => {
      const view = await mounted(
        element("div", [
          element("cf-input", [], {
            "$shelf-mark": cells.mine,
            $value: cells.plain,
          }),
        ]),
      );
      view.cancel();

      expect(view.bindings()).toEqual(["shelfMark"]);
    });

    it("withholds the unlabeled props of an element whose props are a cell holding the mark", async () => {
      const tx = runtime.edit();
      const props = runtime.getCell<unknown>(me, "marked props", undefined, tx);
      props.set({ "shelf-mark": true, title: "anyone's" });
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();

      const view = await mounted(
        element("div", [{
          type: "vnode",
          name: "div",
          props,
          children: [],
        }]),
      );
      view.cancel();

      expect(view.props("title")).toEqual([]);
    });

    it("replaces an element that gains it, so that a prop set before is decided again", async () => {
      const titled = (props: Record<string, unknown>) =>
        element("div", [], { title: cells.plain, ...props });
      const root = valueCell(runtime, me, titled({}));
      const ops: VDomOp[] = [];
      const cancel = new WorkerReconciler({
        onOps: (emitted) => {
          for (const op of emitted) ops.push(op);
        },
        renderConfidentialityCeiling: defaultDisplayCeiling(me),
      }).mount(root.cell);
      await clock.settle();
      const before = ops.length;

      root.set(titled({ "shelf-mark": true }));
      await clock.settle();
      cancel();

      const after = ops.slice(before);
      expect(
        ops.slice(0, before).some((op) =>
          op.op === "set-prop" && op.key === "title"
        ),
      ).toBe(true);
      expect(after.some((op) => op.op === "remove-node")).toBe(true);
      expect(after.some((op) => op.op === "set-prop" && op.key === "title"))
        .toBe(false);
    });
  });

  describe("a nested render", () => {
    it("is bound inside a Shelf to a cell labeled for the viewer alone, and not to an unlabeled one", async () => {
      const rendering = (cell: Cell<unknown>) =>
        element("cf-shelf", [element("cf-render", [], { $cell: cell })]);
      const mine = await mounted(rendering(cells.mine));
      mine.cancel();
      const plain = await mounted(rendering(cells.plain));
      plain.cancel();

      expect(mine.bindings()).toEqual(["cell"]);
      expect(plain.bindings()).toEqual([]);
    });
  });

  describe("what a Shelf is told", () => {
    it("is nothing while every value inside it renders", async () => {
      const view = await mounted(element("cf-shelf", [cells.mine]));
      view.cancel();

      expect(view.props("blockedInside")).toEqual([]);
    });

    it("is that a value inside it was blocked, on every Shelf above the value", async () => {
      const view = await mounted(
        element("cf-shelf", [element("cf-shelf", [cells.plain])]),
      );
      view.cancel();

      expect(view.props("blockedInside")).toEqual([true, true]);
    });

    it("is not what a view sets on it", async () => {
      const view = await mounted(
        element("cf-shelf", [cells.plain], { blockedInside: false }),
      );
      view.cancel();

      expect(view.props("blockedInside")).toEqual([true]);
    });

    it("is not taken away when a view drops a `blockedInside` it had set", async () => {
      const shelf = (props: Record<string, unknown>) =>
        element("cf-shelf", [cells.plain], props);
      const root = valueCell(runtime, me, shelf({ blockedInside: false }));
      const ops: VDomOp[] = [];
      const cancel = new WorkerReconciler({
        onOps: (emitted) => {
          for (const op of emitted) ops.push(op);
        },
        renderConfidentialityCeiling: defaultDisplayCeiling(me),
      }).mount(root.cell);
      await clock.settle();

      root.set(shelf({}));
      await clock.settle();
      cancel();

      expect(
        ops.some((op) => op.op === "remove-prop" && op.key === "blockedInside"),
      ).toBe(false);
    });

    it("is that nothing is blocked once the blocked value is labeled for the viewer", async () => {
      const view = await mounted(element("cf-shelf", [cells.released]));
      const tx = runtime.edit();
      seedStoredEnvelope(tx, {
        space: me,
        id: cells.released.getAsNormalizedFullLink().id!,
        type: "application/json",
        path: [],
      }, {
        value: "mine now",
        cfc: {
          version: 1,
          schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
          labelMap: {
            version: 1,
            entries: [{
              path: [],
              label: { confidentiality: [cfcAtom.user(me)] },
            }],
          },
        },
      } as never);
      expect((await tx.commit().settled).error).toBeUndefined();
      await view.settle();
      view.cancel();

      expect(view.props("blockedInside")).toEqual([true, false]);
      expect(view.texts()).toEqual([NOT_PRIVATE, "mine now"]);
    });
  });

  it("reports a value a Shelf blocked as `render-shelf-audience`", async () => {
    const codes: string[] = [];
    const remove = addCfcDenialListener((denial) => codes.push(denial.code));
    try {
      (await mounted(element("cf-shelf", [cells.plain]))).cancel();
    } finally {
      remove();
    }

    expect(codes).toEqual(["render-shelf-audience"]);
  });
});
