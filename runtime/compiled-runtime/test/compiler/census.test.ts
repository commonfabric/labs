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

    it("returns direct-lowered when reactive callbacks mutate only local arrays, maps, sets, or non-Cell callback parameters", () => {
      const source = `
        const grouped = computed(() => {
          const rows: string[] = [];
          const seen = new Map<string, number>();
          const unique = new Set<string>();
          rows.push("a");
          seen.set("a", 1);
          seen.delete("b");
          unique.delete("c");
          return items.get().reduce((acc, item) => {
            acc.push(item.id);
            return acc;
          }, rows);
        });
        const fromLift = lift(({ plain }: { plain: string[] }) => {
          plain.push("ok");
          return plain;
        });
      `;

      const entries = analyzePatternSource(
        "local-collections.ts",
        "examples",
        source,
      );

      expect(entries.length).toBe(2);
      expect(entries[0].classification).toBe("direct-lowered");
      expect(entries[0].reason).toBeUndefined();
      expect(entries[1].classification).toBe("direct-lowered");
      expect(entries[1].reason).toBeUndefined();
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
        const badRemove = computed(() => {
          Tasks.remove("1");
          return 0;
        });
        const badDelete = computed(() => {
          Tasks.delete("1");
          return 0;
        });
      `;

      const entries = analyzePatternSource(
        "reactive-writes.ts",
        "examples",
        source,
      );

      expect(entries.length).toBe(7);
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
        "cell-remove-in-reactive",
        "cell-delete-in-reactive",
      ]);
    });

    it("returns legacy-compartment with specific reasons for excluded dynamic JS constructs", () => {
      const source = `
        const a = action(async () => { await Promise.resolve(); });
        const b = action(() => Math.random());
        const c = computed(() => Date.now());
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

    it("lowers `Date.now()` in handlers while flagging `Date.now()` in reactive views, scopes shadowed helper functions lexically, and emits `defineHandler`/`defineView` nested inside `pattern()`", () => {
      const source = `
        function computeLabel() {
          return "pure-outer";
        }

        export default pattern(() => {
          const pureOuterView = computed(computeLabel);

          {
            function computeLabel() {
              return Math.random();
            }
            const shadowedInnerView = computed(computeLabel);
          }

          const stillPureOuterView = computed(computeLabel);

          const activeItems = defineView(
            "activeItems",
            scan(Items).filter((item) => item.active),
          );
          const staleClockView = defineView(
            "staleClockView",
            { params: [] },
            () => scan(Items).filter((item) => item.ts < Date.now()),
          );
          const stampAction = action(() => Date.now());
          const saveStamp = defineHandler(
            "saveStamp",
            { params: [] },
            () => {
              const now = Date.now();
              Items.set("1", { ts: now });
              return now;
            },
          );

          return {
            pureOuterView,
            stillPureOuterView,
            activeItems,
            staleClockView,
            stampAction,
            saveStamp,
          };
        });
      `;

      const entries = analyzePatternSource(
        "lexical-and-dsl.tsx",
        "examples",
        source,
      );

      expect(
        entries.map((e) => ({
          kind: e.kind,
          classification: e.classification,
          reason: e.reason,
        })),
      ).toEqual([
        {
          kind: "computed",
          classification: "direct-lowered",
          reason: undefined,
        },
        {
          kind: "computed",
          classification: "legacy-compartment",
          reason: "math-random",
        },
        {
          kind: "computed",
          classification: "direct-lowered",
          reason: undefined,
        },
        {
          kind: "computed",
          classification: "direct-lowered",
          reason: undefined,
        },
        {
          kind: "computed",
          classification: "legacy-compartment",
          reason: "date-now",
        },
        {
          kind: "action",
          classification: "direct-lowered",
          reason: undefined,
        },
        {
          kind: "handler",
          classification: "direct-lowered",
          reason: undefined,
        },
      ]);
    });
  });

  describe("runPatternCorpusCensus()", () => {
    it("returns `loweredPercentage: 0` when no pattern callbacks are present", () => {
      const emptyRoot = Deno.makeTempDirSync({ prefix: "cf-empty-census-" });
      try {
        const report = runPatternCorpusCensus(emptyRoot);
        expect(report.filesScanned).toBe(0);
        expect(report.entries).toEqual([]);
        expect(report.loweredPercentage).toBe(0);
      } finally {
        Deno.removeSync(emptyRoot, { recursive: true });
      }
    });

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
      expect(typeof report.compilerCleanFileCount).toBe("number");
      expect(typeof report.compilerCleanCallbackCount).toBe("number");
      expect(report.compilerCleanCallbackCount).toBeLessThanOrEqual(
        report.loweredDirectlyCount,
      );
      expect(Object.keys(report.reasonsBreakdown).length).toBeGreaterThan(0);
    });

    it("distinguishes syntactic classification from compiler-verified `compilerClean` on `counter.tsx`", async () => {
      const counterUrl = new URL(
        "../../../../patterns/examples/counter/counter.tsx",
        import.meta.url,
      );
      const counterSource = await Deno.readTextFile(counterUrl);
      const counterEntries = analyzePatternSource(
        "patterns/examples/counter/counter.tsx",
        "examples",
        counterSource,
      );
      expect(counterEntries.some((e) => e.compilerClean === false)).toBe(true);

      const cleanDslEntries = analyzePatternSource(
        "patterns/system/clean.ts",
        "system",
        `
          const Items = defineRelation("items", {
            primaryKey: "id",
            writeAuthorizedPrincipals: ["*"],
            columns: { id: "utf8", title: "utf8" },
          });
          export const save = defineHandler(
            "save",
            {
              params: [
                { name: "id", kind: "utf8" },
                { name: "title", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ id, title }) => {
              Items.set(id, { id, title });
              return id;
            },
          );
          export const allItems = defineView("allItems", scan(Items));
        `,
      );
      expect(cleanDslEntries.length).toBe(2);
      expect(cleanDslEntries.every((e) => e.compilerClean === true)).toBe(true);
    });
  });
});
