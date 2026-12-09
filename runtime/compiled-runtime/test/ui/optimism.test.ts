import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import {
  RebaseableOptimisticClient,
  ServerPredecessorCoordinator,
} from "../../src/ui/mod.ts";

interface TodoRow {
  readonly id: string;
  readonly title: string;
}

describe("optimism", () => {
  describe("RebaseableOptimisticClient", () => {
    it("never produces negative multiplicities when a concurrent foreign retraction collides with a rejected local intent", () => {
      const client = new RebaseableOptimisticClient<TodoRow>(10, [
        { key: "t1", row: { id: "t1", title: "Buy milk" } },
      ]);

      // Optimistically delete t1 and insert t2.
      const delIntent = client.submitIntent({
        intentId: "i_del_t1",
        ops: [{ kind: "delete", key: "t1" }],
      });
      const insIntent = client.submitIntent({
        intentId: "i_ins_t2",
        ops: [{
          kind: "insert",
          key: "t2",
          row: { id: "t2", title: "Walk dog" },
        }],
      });

      expect(delIntent.confirmedBaseSeq).toBe(10);
      expect(delIntent.predecessorIntentIds).toEqual([]);
      expect(insIntent.confirmedBaseSeq).toBe(10);
      expect(insIntent.predecessorIntentIds).toEqual(["i_del_t1"]);

      // Synchronous rebase hides t1 and shows t2.
      expect(client.visibleRows()).toEqual([{ id: "t2", title: "Walk dog" }]);

      // Concurrent foreign user retracts t1 first at seq=11.
      client.applyServerDelta({
        seq: 11,
        deltas: [{ key: "t1", weight: -1 }],
      });
      expect(client.confirmedMultiplicity("t1")).toBe(0);

      // Server rejects local i_del_t1 and i_ins_t2; dropping them never subtracts -Delta(I).
      client.applyServerDelta({
        seq: 12,
        deltas: [],
        rejectedIntentIds: ["i_del_t1", "i_ins_t2"],
      });

      expect(client.confirmedMultiplicity("t1")).toBe(0);
      expect(client.confirmedMultiplicity("t2")).toBe(0);
      expect(client.pendingCount).toBe(0);
      expect(client.visibleEntries()).toEqual([]);
    });

    it("settles pending intents by explicit intentId even across empty-delta server seq advances", () => {
      const client = new RebaseableOptimisticClient<TodoRow>(5, []);
      client.submitIntent({
        intentId: "i_noop_or_idempotent",
        ops: [{ kind: "insert", key: "k1", row: { id: "k1", title: "Draft" } }],
      });
      expect(client.visibleRows().length).toBe(1);

      // Authoritative server commits the row at seq=6, then sends an empty-delta ack at seq=7.
      client.applyServerDelta({
        seq: 6,
        deltas: [{
          key: "k1",
          weight: 1,
          row: { id: "k1", title: "Draft" },
        }],
      });
      expect(client.pendingCount).toBe(1);

      client.applyServerDelta({
        seq: 7,
        deltas: [],
        ackIntentIds: ["i_noop_or_idempotent"],
      });
      expect(client.pendingCount).toBe(0);
      expect(client.confirmedSeq).toBe(7);
      expect(client.visibleEntries()).toEqual([{
        key: "k1",
        row: { id: "k1", title: "Draft" },
        multiplicity: 1,
      }]);
    });
  });

  describe("ServerPredecessorCoordinator", () => {
    it("buffers out-of-order dependent intents until predecessors commit and drains them in causal order", () => {
      const coordinator = new ServerPredecessorCoordinator();
      const executionOrder: string[] = [];

      // i_2 arrives over the network before i_1.
      const status2 = coordinator.submitCommand({
        intentId: "i_2",
        predecessorIntentIds: ["i_1"],
        execute: () => {
          executionOrder.push("i_2");
          return { status: "committed", result: "second" };
        },
      });
      expect(status2.status).toBe("buffered");
      expect(coordinator.bufferedCount).toBe(1);
      expect(executionOrder).toEqual([]);

      // i_1 arrives and commits -> i_2 drains automatically in causal order.
      const status1 = coordinator.submitCommand({
        intentId: "i_1",
        predecessorIntentIds: [],
        execute: () => {
          executionOrder.push("i_1");
          return { status: "committed", result: "first" };
        },
      });
      expect(status1.status).toBe("committed");
      expect(coordinator.bufferedCount).toBe(0);
      expect(executionOrder).toEqual(["i_1", "i_2"]);
      expect(coordinator.statusOf("i_2")?.status).toBe("committed");
    });

    it("cancels buffered and arriving dependents when a predecessor fails or alters expected labels", () => {
      const coordinator = new ServerPredecessorCoordinator();
      let dependentRan = false;

      // Buffer i_child waiting on i_root.
      coordinator.submitCommand({
        intentId: "i_child",
        predecessorIntentIds: ["i_root"],
        execute: () => {
          dependentRan = true;
          return { status: "committed" };
        },
      });

      // i_root refuses -> i_child cancels automatically without running.
      const rootStatus = coordinator.submitCommand({
        intentId: "i_root",
        predecessorIntentIds: [],
        execute: () => ({ status: "refused", reason: "ACL revoked" }),
      });
      expect(rootStatus.status).toBe("refused");
      expect(dependentRan).toBe(false);
      expect(coordinator.statusOf("i_child")?.status).toBe(
        "canceled-predecessor-failed",
      );

      // A predecessor that commits but alters expected labels also cancels dependents.
      coordinator.submitCommand({
        intentId: "i_label_shift",
        predecessorIntentIds: [],
        execute: () => ({
          status: "committed",
          alteredExpectedLabels: true,
        }),
      });
      let lateDependentRan = false;
      const lateStatus = coordinator.submitCommand({
        intentId: "i_late",
        predecessorIntentIds: ["i_label_shift"],
        execute: () => {
          lateDependentRan = true;
          return { status: "committed" };
        },
      });
      expect(lateStatus.status).toBe("canceled-predecessor-failed");
      expect(lateDependentRan).toBe(false);
    });
  });
});
