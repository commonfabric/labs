import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { element, fixture, key, mount, template } from "../../test/fixtures.ts";
import { StreamController } from "./mod.ts";

describe("StreamController", () => {
  const target = { subscription: 5, instance: 1, hole: 0 };

  /** Helper for driving the renderer and measuring individual frame writes. */
  function setup() {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("p", [{ kind: "Hole", hole: 0 }, { kind: "Hole", hole: 1 }]),
        [{ kind: "Text" }, { kind: "Text" }],
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const paragraph = root.elements("p")[0];
    const frames: (() => void)[] = [];
    const writes: string[][] = [];
    const clock = { time: 10 };
    const controller = new StreamController(
      (changes) => {
        writes.push(changes.map((c) => c.value));
        expect(renderer.apply(changes)).toEqual([]);
      },
      (flush) => frames.push(flush),
      () => clock.time,
    );
    function paint() {
      expect(frames.length).toBe(1);
      frames.shift()!();
    }
    return { root, paragraph, controller, clock, paint, writes };
  }

  describe("instance members", () => {
    describe("chunk()", () => {
      it("writes one literal text value per dirty hole per frame", () => {
        const { root, paragraph, controller, clock, paint, writes } = setup();
        const first = controller.open(target);
        const second = controller.open({ ...target, hole: 1 });
        const text = paragraph.childNodes[0];
        clock.time = 15;
        controller.chunk(first, "<img");
        controller.chunk(second, "🌿");
        clock.time = 18;
        controller.chunk(first, " src=x>");
        expect(controller.metrics(first)).toEqual({
          chunkCount: 2,
          firstChunkMs: 5,
        });
        expect(paragraph.textContent).toBe("");
        clock.time = 26;
        paint();
        expect(paragraph.textContent).toBe("<img src=x>🌿");
        expect(root.elements("img")).toEqual([]);
        controller.chunk(first, "é");
        paint();
        expect(writes).toEqual([["<img src=x>", "🌿"], ["<img src=x>é"]]);
        expect(paragraph.textContent).toBe("<img src=x>é🌿");
        expect(root.elements("p")[0]).toBe(paragraph);
        expect(paragraph.childNodes[0]).toBe(text);
        expect(controller.metrics(first)).toEqual({
          chunkCount: 3,
          firstChunkMs: 5,
          firstRenderMs: 16,
        });
      });

      it("batches parts in a microtask when the host has no paint loop", async () => {
        const values: string[] = [];
        const controller = new StreamController((changes) => {
          for (const change of changes) values.push(change.value);
        });
        const handle = controller.open(target);
        controller.chunk(handle, "a");
        controller.chunk(handle, "b");
        expect(values).toEqual([]);
        await new Promise<void>((resolve) => queueMicrotask(resolve));
        expect(values).toEqual(["ab"]);
      });
    });

    describe("open()", () => {
      it("clears a superseded hole and drops old parts and settlements", () => {
        const { controller, paragraph, paint, writes } = setup();
        const old = controller.open(target);
        controller.chunk(old, "old");
        paint();
        controller.chunk(old, " queued");
        const current = controller.open({ ...target });
        expect(paragraph.textContent).toBe("");
        controller.chunk(current, "new");
        controller.chunk(old, "late");
        controller.replace(old, "late replay");
        expect(controller.commit(old, "stale")).toBeUndefined();
        controller.cancel(old);
        paint();
        expect(writes).toEqual([["old"], [""], ["new"]]);
        expect(controller.metrics(current)?.chunkCount).toBe(1);
        expect(controller.size).toBe(1);
      });

      it("matches region paths by value and isolates subscriptions", () => {
        const writes: string[] = [];
        const controller = new StreamController((changes) => {
          for (const change of changes) writes.push(change.value);
        }, (flush) => flush());
        const region = () => ({
          instance: { instance: 1, region: 2 },
          region: 3,
        });
        const old = controller.open({ ...target, instance: region() });
        const other = controller.open({
          subscription: 6,
          instance: region(),
          hole: 0,
        });
        const current = controller.open({ ...target, instance: region() });
        controller.chunk(old, "late");
        controller.chunk(current, "one");
        controller.close(5);
        controller.chunk(other, "two");
        expect(writes).toEqual(["one", "", "two"]);
        expect(controller.size).toBe(1);
      });
    });

    describe("commit()", () => {
      it("keeps matching text in place and ignores a queued frame after handoff", () => {
        const { controller, paragraph, paint, writes } = setup();
        const handle = controller.open(target, 2);
        controller.chunk(handle, "complete");
        paint();
        controller.chunk(handle, " obsolete");
        expect(controller.commit(handle, "complete")).toEqual({
          chunkCount: 2,
          firstChunkMs: 8,
          firstRenderMs: 8,
        });
        paint();
        controller.chunk(handle, "late");
        expect(controller.commit(handle, "again")).toBeUndefined();
        expect(writes).toEqual([["complete"]]);
        expect(paragraph.textContent).toBe("complete");
        expect(controller.size).toBe(0);
      });

      it("renders the final row directly when it arrives before paint", () => {
        const { controller, paragraph, paint, writes } = setup();
        const handle = controller.open(target);
        controller.chunk(handle, "prefix");
        expect(controller.commit(handle, "prefix and tail")?.firstRenderMs)
          .toBeUndefined();
        paint();
        expect(paragraph.textContent).toBe("prefix and tail");
        expect(writes).toEqual([["prefix and tail"]]);
      });
    });

    describe("replace()", () => {
      it("replaces a reconnect prefix once and resumes incremental delivery", () => {
        const { controller, paragraph, paint, writes } = setup();
        const old = controller.open(target);
        controller.chunk(old, "a");
        paint();
        controller.close(target.subscription);
        const current = controller.open(target);
        controller.replace(current, "ab");
        controller.replace(current, "ab");
        paint();
        controller.replace(current, "abc");
        controller.chunk(current, "d");
        paint();
        expect(paragraph.textContent).toBe("abcd");
        expect(writes).toEqual([["a"], [""], ["ab"], ["abcd"]]);
        controller.replace(current, "");
        expect(paragraph.textContent).toBe("");
        expect(controller.size).toBe(0);
      });
    });

    describe("cancel()", () => {
      it("drops unpainted text and clears a failed generation before its next frame", () => {
        const { controller, paragraph, paint, writes } = setup();
        const a = controller.open(target);
        controller.chunk(a, "a");
        paint();
        const b = controller.open({ ...target, hole: 1 });
        controller.chunk(a, "b");
        controller.chunk(b, "c");
        controller.cancel(a);
        controller.close(target.subscription);
        paint();
        expect(paragraph.textContent).toBe("");
        expect(writes).toEqual([["a"], [""]]);
        expect(controller.metrics(a)).toBeUndefined();
        expect(controller.size).toBe(0);
      });
    });
  });
});
