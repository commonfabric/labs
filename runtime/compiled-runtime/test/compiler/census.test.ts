import { dirname, fromFileUrl, resolve } from "@std/path";
import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import {
  analyzePatternSource,
  runPatternCorpusCensus,
} from "../../src/compiler/mod.ts";

const REPO_ROOT = resolve(
  dirname(fromFileUrl(import.meta.url)),
  "../../../..",
);

describe("census", () => {
  describe("analyzePatternSource()", () => {
    it("returns direct-lowered for pure reactive expressions and handler writes", () => {
      const source = `
        const total = computed(() => items.get().filter((x) => x.active).length);
        const mapped = lift(({ items }: { items: number[] }) => items.map((n) => n * 2));
        const derived = derive(count, (n) => n + 1);
        const save = handler((ev, { count }) => {
          count.set(ev.value);
        });
        const bump = action(() => {
          items.push({ id: 1 });
        });
      `;

      const entries = analyzePatternSource("sample.tsx", "examples", source);

      expect(entries.length).toBe(5);
      expect(entries.map((e) => e.kind)).toEqual([
        "computed",
        "lift",
        "derive",
        "handler",
        "action",
      ]);
      for (const entry of entries) {
        expect(entry.classification).toBe("direct-lowered");
        expect(entry.reason).toBeUndefined();
      }
    });

    it("returns direct-lowered when reactive callbacks mutate only local arrays or maps", () => {
      const source = `
        const grouped = computed(() => {
          const rows: string[] = [];
          const seen = new Map<string, number>();
          rows.push("a");
          seen.set("a", 1);
          return rows;
        });
      `;

      const entries = analyzePatternSource(
        "local-collections.ts",
        "examples",
        source,
      );

      expect(entries.length).toBe(1);
      expect(entries[0].classification).toBe("direct-lowered");
      expect(entries[0].reason).toBeUndefined();
    });

    it("returns direct-lowered when JSX onClick attributes inside computed or pattern call .send()", () => {
      const source = `
        export default pattern(() => {
          const view = computed(() => (
            <cf-button onClick={() => removeItem.send({ id: 1 })}>Remove</cf-button>
          ));
          return {
            [UI]: (
              <cf-button oncf-send={() => submit.send({ ok: true })}>Go</cf-button>
            ),
            view,
          };
        });
      `;

      const entries = analyzePatternSource(
        "jsx-events.tsx",
        "examples",
        source,
      );

      expect(entries.length).toBe(1);
      expect(entries[0].kind).toBe("computed");
      expect(entries[0].classification).toBe("direct-lowered");
    });

    it("returns pure-local-loop-ssa for loops, try-catch, and local let reassignments", () => {
      const source = `
        const summed = computed(() => {
          let acc = 0;
          for (const item of items.get()) {
            acc += item.value;
          }
          return acc;
        });
        const guarded = lift((x: string) => {
          try {
            return JSON.parse(x);
          } catch {
            return null;
          }
        });
        const counted = computed(() => {
          let total = 0;
          total = 1;
          return total;
        });
      `;

      const entries = analyzePatternSource("loops.ts", "examples", source);

      expect(entries.length).toBe(3);
      expect(entries[0].classification).toBe("pure-local-loop-ssa");
      expect(entries[0].reason).toBe("local-loop");
      expect(entries[1].classification).toBe("pure-local-loop-ssa");
      expect(entries[1].reason).toBe("try-catch");
      expect(entries[2].classification).toBe("pure-local-loop-ssa");
      expect(entries[2].reason).toBe("local-let-reassignment");
    });

    it("returns reactive-write-refactor when reactive callbacks mutate cells or streams", () => {
      const source = `
        const badSet = computed(() => {
          other.set(1);
          return 1;
        });
        const badPush = lift(({ items }: { items: Writable<number[]> }) => {
          items.push(2);
          return items.get();
        });
        const badUpdate = derive(count, (n) => {
          count.update((v) => v + n);
          return n;
        });
        const badSend = computed(() => {
          stream.send({ ok: true });
          return true;
        });
        const badKeySet = computed(() => {
          mapCell.key("k").set(42);
          return 42;
        });
      `;

      const entries = analyzePatternSource(
        "reactive-writes.ts",
        "examples",
        source,
      );

      expect(entries.length).toBe(5);
      for (const entry of entries) {
        expect(entry.classification).toBe("reactive-write-refactor");
        expect(entry.reason).toBeDefined();
      }
      expect(entries.map((e) => e.reason)).toEqual([
        "cell-set-in-reactive",
        "cell-push-in-reactive",
        "cell-update-in-reactive",
        "stream-send-in-reactive",
        "cell-set-in-reactive",
      ]);
    });

    it("returns legacy-compartment with specific reasons for excluded dynamic JS constructs", () => {
      const source = `
        const a = action(async () => { await Promise.resolve(); });
        const b = action(() => Math.random());
        const c = action(() => Date.now());
        const d = action(() => eval("1+1"));
        const e = action(() => new Function("return 1")());
        const f = action(() => setTimeout(() => {}, 10));
        const g = action(() => new Proxy({}, {}));
        const h = action(() => new Promise(() => {}));
        const i = action(() => Object.setPrototypeOf({}, null));
        const j = action(() => ({}).__proto__);
        const k = action(() => { class Sub extends Base {} return Sub; });
        const m = action(() => import("./mod.ts"));
      `;

      const entries = analyzePatternSource("legacy.ts", "examples", source);

      expect(entries.map((e) => e.classification)).toEqual(
        new Array(12).fill("legacy-compartment"),
      );
      expect(entries.map((e) => e.reason)).toEqual([
        "async-await",
        "math-random",
        "date-now",
        "eval-or-function",
        "eval-or-function",
        "timer",
        "proxy",
        "new-promise",
        "prototype-mutation",
        "prototype-mutation",
        "class-extends",
        "dynamic-import",
      ]);
    });

    it("isolates inner handler violations from an outer pure pattern body", () => {
      const source = `
        export default pattern(() => {
          const title = computed(() => "ok");
          const roll = action(() => Math.random());
          return { title, roll };
        });
      `;

      const entries = analyzePatternSource("nested.tsx", "examples", source);

      expect(entries.length).toBe(2);
      expect(entries[0].kind).toBe("computed");
      expect(entries[0].classification).toBe("direct-lowered");
      expect(entries[1].kind).toBe("action");
      expect(entries[1].classification).toBe("legacy-compartment");
      expect(entries[1].reason).toBe("math-random");
    });
  });

  describe("runPatternCorpusCensus()", () => {
    it("scans the repository patterns directory and computes consistent totals", () => {
      const report = runPatternCorpusCensus(REPO_ROOT);

      expect(report.filesScanned).toBeGreaterThanOrEqual(150);
      expect(report.reactiveCallbacksTotal).toBeGreaterThan(0);
      expect(report.handlersTotal).toBeGreaterThan(0);
      expect(
        report.loweredDirectlyCount +
          report.reactiveWriteCount +
          report.legacyCompartmentCount,
      ).toBe(report.entries.length);
      expect(report.loweredPercentage).toBeGreaterThanOrEqual(90);
      expect(report.loweredPercentage).toBeLessThanOrEqual(100);
      expect(Object.keys(report.reasonsBreakdown).length).toBeGreaterThan(0);
    });
  });
});
