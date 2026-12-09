import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import { compilePatternSource } from "../../src/compiler/mod.ts";

describe("lower", () => {
  describe("compilePatternSource()", () => {
    it("lowers relations, aspects, query operators, SSA functions, surfaces, and rules into a deterministic PlanBundle", () => {
      const source = `
        interface Task {
          id: string;
          title: string;
          priority: number;
          done: boolean;
          avatarUrl: string;
          ownerCap: CapabilityRef;
        }

        const Tasks = defineRelation<Task>("tasks", {
          primaryKey: "id",
        });

        const AuditedNotes = defineAspect("audited_notes", {
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: 2,
          columns: {
            note: "utf8",
            score: "i64",
          },
        });

        const activeTasks = scan(Tasks)
          .filter((t) => t.id === "root")
          .withAspects([AuditedNotes], {
            cardinality: "one",
            acceptScope: "spaceOwner",
            rowMode: "cleared",
          })
          .topK({ orderBy: "priority", direction: "desc", limit: 25 });

        const noteCounts = scan(Tasks)
          .withAspect(AuditedNotes, { rowMode: "cleared" })
          .aggregate({ groupBy: ["done"], op: "count", rowMode: "cleared" });

        const upsertTask = handler((ev) => {
          const seq = allocateSeq("task_seq");
          const existing = Tasks.get(ev.id);
          if (existing.done) {
            Tasks.set(ev.id, { title: ev.title, priority: seq });
          } else {
            Tasks.set(ev.id, { title: "fallback", priority: seq });
          }
          return seq;
        });

        defineRule("sync_rule", {
          sponsorDid: "did:key:alice",
          trigger: activeTasks,
          wakeMode: "coalesce",
          handler: upsertTask,
          maxHops: 4,
          fuelBudgetPerWindow: 8000,
        });

        export default pattern(() => {
          return (
            <TrustedSurface id="task-board" source={activeTasks}>
              <img src={activeTasks.avatarUrl} />
              <span>{activeTasks.title}</span>
              <input $value={draftTitle} />
              <Companion edge="profile" space="did:key:bob" source={noteCounts} />
            </TrustedSurface>
          );
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/task-board.tsx",
        sourceText: source,
      });
      const bundleAgain = compilePatternSource({
        file: "patterns/examples/task-board.tsx",
        sourceText: source,
      });

      expect(bundle.planHash).toMatch(/^blake3:[0-9a-f]{64}$/);
      expect(bundle.planHash).toBe(bundleAgain.planHash);
      expect(bundle.patternName).toBe("task-board");
      expect(bundle.relations.length).toBe(2);
      expect(bundle.relations[0].tableKind).toBe("relation");
      expect(bundle.relations[0].skipPolicy).toBe("forbidden");
      expect(bundle.relations[1].tableKind).toBe("statement");
      expect(bundle.relations[1].skipPolicy).toBe("audited");
      expect(bundle.relations[1].sharedPartitionMaxExistenceConfId).toBe(2);

      const opKinds = bundle.operators.map((op) => op.kind);
      expect(opKinds).toContain("scan");
      expect(opKinds).toContain("filter");
      expect(opKinds).toContain("left_aspect_join");
      expect(opKinds).toContain("top_k");
      expect(opKinds).toContain("aggregate");

      const handlerFn = bundle.functions.find((fn) => fn.name === "upsertTask");
      expect(handlerFn).toBeDefined();
      expect(handlerFn?.role).toBe("handler");
      expect(handlerFn?.declaredReadRelations).toEqual([1]);
      expect(handlerFn?.declaredWriteRelations).toEqual([1]);

      const ops = handlerFn?.instructions.map((ins) => ins.op) ?? [];
      expect(ops).toContain("allocate_seq");
      expect(ops).toContain("read_tuple");
      expect(ops).toContain("write_tuple");
      expect(ops).toContain("pc_push");
      expect(ops).toContain("pc_pop");
      expect(ops).toContain("ret");

      const trustedSurface = bundle.surfaces.find((s) => s.trusted);
      expect(trustedSurface).toBeDefined();
      expect(trustedSurface?.surfaceId).toBe("task-board");
      expect(trustedSurface?.htmlTemplate).toContain("data-cf-slot");
      expect(trustedSurface?.slotBindings.map((b) => b.sinkClass)).toEqual([
        "remote_load",
        "display",
      ]);
      expect(trustedSurface?.userInputSlots).toEqual(["draftTitle"]);
      expect(trustedSurface?.firstScreenCompanionEdges.length).toBe(1);
      expect(trustedSurface?.firstScreenCompanionEdges[0].edgeName).toBe(
        "profile",
      );

      expect(bundle.rules.length).toBe(1);
      expect(bundle.rules[0].handlerFn).toBe("upsertTask");
      expect(bundle.rules[0].sponsorDid).toBe("did:key:alice");

      expect(bundle.diagnostics.filter((d) => d.severity === "error")).toEqual(
        [],
      );
    });

    it("emits UNSAFE_SKIP_POLICY error when cleared rowMode targets a forbidden aspect", () => {
      const source = `
        const Items = defineRelation("items", {
          primaryKey: "id",
          columns: { id: "utf8", owner: "cap" },
        });
        const SecretTags = defineAspect("secret_tags", {
          skipPolicy: "forbidden",
          columns: { tag: "utf8" },
        });

        const view = scan(Items).withAspect(SecretTags, { rowMode: "cleared" });
        const countCleared = scan(Items)
          .withAspect(SecretTags, { rowMode: "fail" })
          .clearedCount();
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/unsafe-skip.ts",
        sourceText: source,
      });

      const unsafe = bundle.diagnostics.filter(
        (d) => d.code === "UNSAFE_SKIP_POLICY",
      );
      expect(unsafe.length).toBe(2);
      for (const diag of unsafe) {
        expect(diag.severity).toBe("error");
      }
    });

    it("emits REACTIVE_WRITE_FORBIDDEN error when a computed callback mutates a cell", () => {
      const source = `
        const Tasks = defineRelation("tasks", {
          primaryKey: "id",
          columns: { id: "utf8", title: "utf8" },
        });
        const badDerived = computed(() => {
          Tasks.set("1", { title: "oops" });
          return 1;
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/reactive-write.ts",
        sourceText: source,
      });

      const writeDiags = bundle.diagnostics.filter(
        (d) => d.code === "REACTIVE_WRITE_FORBIDDEN",
      );
      expect(writeDiags.length).toBe(1);
      expect(writeDiags[0].severity).toBe("error");
    });

    it("emits UNBOUNDED_RESULT and UNINDEXED_SCAN cost-opt-in diagnostics", () => {
      const source = `
        const Tasks = defineRelation("tasks", {
          primaryKey: "id",
          columns: { id: "utf8", status: "utf8", title: "utf8" },
        });
        const unindexed = scan(Tasks).filter((t) => t.status === "open");
        const fullSort = scan(Tasks).orderBy("title", "asc");
        export default pattern(() => <ul>{unindexed.map((t) => <li>{t.title}</li>)}</ul>);
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/cost-diags.tsx",
        sourceText: source,
      });

      const unindexedDiags = bundle.diagnostics.filter(
        (d) => d.code === "UNINDEXED_SCAN",
      );
      const unboundedDiags = bundle.diagnostics.filter(
        (d) => d.code === "UNBOUNDED_RESULT",
      );
      expect(unindexedDiags.length).toBe(1);
      expect(unindexedDiags[0].severity).toBe("cost-opt-in");
      expect(unboundedDiags.length).toBeGreaterThanOrEqual(2);
      for (const diag of unboundedDiags) {
        expect(diag.severity).toBe("cost-opt-in");
      }
    });

    it("wraps unlowerable dynamic callbacks in LegacyCompartmentNode with LEGACY_COMPARTMENT diagnostic", () => {
      const source = `
        const Tasks = defineRelation("tasks", {
          primaryKey: "id",
          columns: { id: "utf8", score: "f64" },
        });
        const rollScore = action((ev) => {
          Tasks.set(ev.id, { score: Math.random() });
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/legacy-wrap.ts",
        sourceText: source,
      });

      expect(bundle.legacyNodes.length).toBe(1);
      expect(bundle.legacyNodes[0].reason).toBe("math-random");
      expect(bundle.legacyNodes[0].inputRelations).toEqual([1]);
      expect(bundle.legacyNodes[0].outputRelations).toEqual([1]);

      const legacyDiags = bundle.diagnostics.filter(
        (d) => d.code === "LEGACY_COMPARTMENT",
      );
      expect(legacyDiags.length).toBe(1);
      expect(legacyDiags[0].severity).toBe("cost-opt-in");
    });
  });
});
