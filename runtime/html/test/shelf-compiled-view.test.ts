import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import { Runtime, UI } from "@commonfabric/runner";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import { rendererVDOMSchema } from "@commonfabric/runner/schemas";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { clock } from "@commonfabric/test-support/fake-clock";
import { describe, it } from "@commonfabric/test-support/test";

import type { VDomOp } from "../src/vdom-ops.ts";
import { WorkerReconciler } from "../src/worker/reconciler.ts";

const viewer = await Identity.fromPassphrase("shelf compiled view");
const space = (await Identity.fromPassphrase("shelf compiled view space"))
  .did();
const NOT_PRIVATE = "Not shown: this part isn't private.";

/**
 * A pattern whose view holds a Shelf around its own markup, a private draft
 * and list, values computed from the draft, and a value the space shares.
 */
const PROGRAM = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: `
      import {
        computed,
        type Confidential,
        type CurrentPrincipal,
        pattern,
        UI,
        Writable,
      } from "commonfabric";
      type Mine<T> = Confidential<T, readonly [{
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      }]>;
      export default pattern<Record<string, never>>(() => {
        const draft = new Writable.perUser<Mine<string>>("my draft");
        const notes = new Writable.perUser<Mine<string[]>>(["one", "two"]);
        const shared = new Writable.perSpace<string>("the space's");
        const shout = computed(() => draft.get().toUpperCase());
        const mixed = computed(() => draft.get() + " and " + shared.get());
        return {
          [UI]: (
            <div>
              <cf-shelf>
                <b title="A heading">Notes</b>
                <cf-input $value={draft} />
                <span>{draft}</span>
                <span>{shout}</span>
                <span>{mixed}</span>
                <em>{shared}</em>
                <ul>{notes.map((note) => <li>{note}</li>)}</ul>
              </cf-shelf>
              <cf-textarea shelfMark $value={shared} />
              <p>{shared}</p>
            </div>
          ),
        };
      });
    `,
  }],
};

describe("shelf-compiled-view", () => {
  // The view a compiled pattern stores holds its markup in documents with no
  // label, and delivers each child through a cell, so this is what tells
  // markup from the values it shows.

  /**
   * What the pattern's view holds once its viewer's display has rendered it
   * and settled: each text with the tag of the element holding it, each
   * binding as `$<prop>` and each `title` prop as `title=<value>`, with the
   * tag of the element it is set on.
   */
  const rendered = async (): Promise<[string, string][]> => {
    const storageManager = StorageManager.emulate({ as: viewer });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
    });
    try {
      const tx = runtime.edit();
      const pattern = await runtime.patternManager.compilePattern(PROGRAM, {
        space,
        tx,
      });
      const piece = runtime.run(
        tx,
        pattern,
        {},
        runtime.getCell(space, "shelf compiled view", undefined, tx),
      );
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
      await runtime.idle();
      await storageManager.synced();

      const ops: VDomOp[] = [];
      const cancel = new WorkerReconciler({
        onOps: (emitted) => {
          for (const op of emitted) ops.push(op);
        },
        renderConfidentialityCeiling: defaultDisplayCeiling(viewer.did()),
      }).mount(piece.key(UI).asSchema(rendererVDOMSchema));
      await clock.settle();
      await runtime.idle();
      await clock.settle();
      cancel();

      const tags = new Map<number, string>();
      const removed = new Set<number>();
      const parents = new Map<number, number>();
      const texts = new Map<number, string>();
      const held: [string, string][] = [];
      for (const op of ops) {
        if (op.op === "create-element") tags.set(op.nodeId, op.tagName);
        if (op.op === "create-text") texts.set(op.nodeId, op.text);
        if (op.op === "update-text") texts.set(op.nodeId, op.text);
        if (op.op === "remove-node") removed.add(op.nodeId);
        if (op.op === "insert-child") parents.set(op.childId, op.parentId);
        if (op.op === "set-prop" && op.key === "title") {
          held.push([tags.get(op.nodeId)!, `title=${String(op.value)}`]);
        }
        if (op.op === "set-binding") {
          held.push([tags.get(op.nodeId)!, `$${op.propName}`]);
        }
      }
      const live = (nodeId: number): boolean => {
        for (
          let id: number | undefined = nodeId;
          id !== undefined;
          id = parents.get(id)
        ) {
          if (removed.has(id)) return false;
        }
        return true;
      };
      for (const [nodeId, text] of texts) {
        const parent = parents.get(nodeId);
        if (parent !== undefined && live(nodeId)) {
          held.push([tags.get(parent)!, text]);
        }
      }
      return held;
    } finally {
      await runtime.dispose();
      await storageManager.close();
    }
  };

  it("renders a Shelf's markup, private values and values computed from one, a shared input among them, and blocks a shared value there", async () => {
    const held = await rendered();

    expect(held).toContainEqual(["b", "Notes"]);
    expect(held).toContainEqual(["b", "title=A heading"]);
    expect(held).toContainEqual(["span", "my draft"]);
    expect(held).toContainEqual(["span", "MY DRAFT"]);
    expect(held).toContainEqual(["span", "my draft and the space's"]);
    expect(held).toContainEqual(["li", "one"]);
    expect(held).toContainEqual(["li", "two"]);
    expect(held.filter(([, text]) => text === NOT_PRIVATE)).toEqual([
      ["cf-cfc-blocked", NOT_PRIVATE],
    ]);
    expect(held.filter(([, text]) => text === "the space's")).toEqual([
      ["p", "the space's"],
    ]);
  });

  it("binds a Shelf's input to the private draft, and withholds a marked field's binding to a shared cell", async () => {
    const held = await rendered();

    expect(held.filter(([, text]) => text === "$value")).toEqual([
      ["cf-input", "$value"],
    ]);
  });
});
