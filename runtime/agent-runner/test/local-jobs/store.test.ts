import type { BrowsingScopeRecord } from "@commonfabric/cf-harness/browsing/scope-record";
import { normalizeClause } from "@commonfabric/runner/cfc";
import { expect } from "@std/expect";
import { spy } from "@std/testing/mock";
import { Database } from "@db/sqlite";
import { fromFileUrl, join } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import {
  type LocalJob,
  type LocalJobEvent,
  type LocalJobRequest,
  LocalJobStore,
  RUNNER_RESTARTED,
} from "../../src/local-jobs/store.ts";

/** A request with plain inputs. */
const request = (task = "Name a moon of Saturn."): LocalJobRequest => ({
  task,
  resultSchema: { type: "object", properties: { answer: { type: "string" } } },
});

const PERSON = "did:key:zPerson";

/** What a job whose browser host keeps sessions declares. */
const SESSIONS = { browserHost: { sessions: true } };

/** The SHA-256 of `text`, in hex, as an intent's prompt digest is. */
const digestOf = async (text: string): Promise<string> =>
  Array.from(
    new Uint8Array(
      await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)),
    ),
    (byte) => byte.toString(16).padStart(2, "0"),
  ).join("");

/** Helper for tests, which narrows an enqueue to the job it added. */
const added = (
  result: ReturnType<LocalJobStore["enqueue"]>,
): { job: LocalJob; created: boolean } => {
  if ("conflict" in result) throw new Error(result.conflict);
  if ("refusal" in result) throw new Error(result.refusal.error);
  return result;
};

/** Helper for tests, which opens an in-memory store on a fixed clock. */
const openStore = () => {
  let tick = 0;
  let id = 0;
  return LocalJobStore.open(":memory:", {
    now: () => new Date(Date.UTC(2026, 9, 5, 12, 0, tick++)),
    newId: () => `job-${++id}`,
  });
};

describe("local-jobs/store", () => {
  describe("enqueue()", () => {
    it("adds a queued job with its first event", () => {
      const store = openStore();
      const { job, created } = added(store.enqueue(
        "cfs:weaver",
        "ask",
        "key-1",
        request(),
      ));

      expect(created).toBe(true);
      expect(job).toMatchObject({
        id: "job-1",
        caller: "cfs:weaver",
        profile: "ask",
        idempotencyKey: "key-1",
        request: request(),
        state: "queued",
        seq: 1,
        commands: [],
        createdAt: "2026-10-05T12:00:00.000Z",
      });
      expect(store.events("job-1")).toEqual([{
        seq: 1,
        at: "2026-10-05T12:00:00.000Z",
        kind: "state",
        body: { state: "queued" },
      }]);
    });

    it("returns the existing job for a key resent with the same request, whatever its key order", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "key-1", {
        task: "t",
        resultSchema: { type: "object", required: ["a"] },
      });

      const again = added(store.enqueue("cfs:weaver", "ask", "key-1", {
        resultSchema: { required: ["a"], type: "object" },
        task: "t",
      }));

      expect(again.created).toBe(false);
      expect(again.job.id).toBe("job-1");
      expect(store.list(10)).toHaveLength(1);
    });

    it("compares nested JSON values independently of object key order but preserves array order", () => {
      const store = openStore();
      const original = {
        ...request(),
        context: { outer: { b: [1, 2], a: { x: "yes", y: 3 } } },
      };
      try {
        store.enqueue("c", "ask", "k", original);
        expect(
          added(
            store.enqueue("c", "ask", "k", {
              ...original,
              context: { outer: { a: { y: 3, x: "yes" }, b: [1, 2] } },
            }),
          ).created,
        ).toBe(false);
        expect(
          store.enqueue("c", "ask", "k", {
            ...original,
            context: { outer: { b: [2, 1], a: { x: "yes", y: 3 } } },
          }),
        ).toHaveProperty("conflict");
        expect(
          store.enqueue("c", "ask", "k", {
            ...original,
            context: { outer: { b: [1, 2], a: { x: "no", y: 3 } } },
          }),
        ).toHaveProperty("conflict");
      } finally {
        store.close();
      }
    });

    it("compares the JSON-normalized request and retries a stored sorted row after reopening", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-hash-" });
      const path = join(dir, "jobs.sqlite");
      let store = LocalJobStore.open(path);
      const original = {
        ...request(),
        context: {
          missing: undefined,
          negativeZero: -0,
          infinite: Infinity,
          array: [undefined, 1],
        },
      };
      try {
        const job = added(store.enqueue("c", "ask", "k", original)).job;
        expect(
          added(
            store.enqueue(
              "c",
              "ask",
              "k",
              JSON.parse(JSON.stringify(original)),
            ),
          ).job.id,
        ).toBe(job.id);
        store.close();
        const db = new Database(path);
        try {
          const sorted = JSON.stringify(
            original,
            (_key, value) =>
              value && typeof value === "object" && !Array.isArray(value)
                ? Object.fromEntries(
                  Object.keys(value).sort().map((key) => [key, value[key]]),
                )
                : value,
          );
          db.prepare("UPDATE jobs SET request_json = ? WHERE id = ?").run(
            sorted,
            job.id,
          );
        } finally {
          db.close();
        }
        store = LocalJobStore.open(path);
        expect(added(store.enqueue("c", "ask", "k", original)).job.id).toBe(
          job.id,
        );
      } finally {
        store.close();
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("returns a conflict, adding nothing, for a key resent with a different request or profile", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "key-1", request());

      expect(store.enqueue("cfs:weaver", "ask", "key-1", request("x")))
        .toEqual({
          conflict:
            "The idempotency key `key-1` already names a different request.",
        });
      expect(store.enqueue("cfs:weaver", "other", "key-1", request()))
        .toHaveProperty("conflict");
      expect(store.list(10)).toHaveLength(1);
    });

    it("keeps one caller's keys apart from another's", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "key-1", request());

      const other = added(
        store.enqueue("moments", "ask", "key-1", request("x")),
      );

      expect(other.created).toBe(true);
    });
  });

  describe("messages", () => {
    const body = (key: string, instructions?: string) => ({
      caller: "cfs:weaver",
      idempotencyKey: key,
      message: key,
      ...(instructions !== undefined ? { instructions } : {}),
    });
    const accept = (
      store: LocalJobStore,
      id: string,
      key: string,
      instructions?: string,
    ) => {
      const accepted = store.acceptMessage(id, body(key, instructions));
      if ("code" in accepted) throw new Error(accepted.code);
      return accepted;
    };
    const seed = () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "initial", request());
      return store;
    };

    it("takes messages in acceptance order only while the holder is running", () => {
      const store = seed();
      try {
        accept(store, "job-1", "A");
        accept(store, "job-1", "B");
        expect(store.takeMessages("job-1", 1)).toEqual([]);
        store.claimNext();
        expect(store.takeMessages("job-1", 2)).toEqual(["A", "B"]);
        expect(store.takeMessages("job-1", 3)).toEqual([]);
        expect(store.get("job-1")?.messages).toMatchObject([{
          key: "A",
          delivery: "delivered",
          turn: 2,
        }, { key: "B", delivery: "delivered", turn: 2 }]);
      } finally {
        store.close();
      }
    });

    it("opens one follow-up and moves the remaining messages before the terminal event", () => {
      const store = seed();
      try {
        store.claimNext();
        accept(store, "job-1", "A");
        accept(store, "job-1", "B");
        const seen: [string, LocalJobEvent][] = [];
        store.subscribe((id, event) => seen.push([id, event]));
        store.finish("job-1", { state: "completed", recordedRun: true });
        expect(store.events("job-1").slice(-3).map((event) => event.body))
          .toEqual([
            { key: "A", delivery: "follow-up", jobId: "job-2" },
            { key: "B", delivery: "moved", jobId: "job-2" },
            { state: "completed" },
          ]);
        for (const id of ["job-1", "job-2"]) {
          expect(seen.filter(([job]) => job === id).map(([, event]) => event))
            .toEqual(store.events(id, id === "job-1" ? 4 : 0));
        }
        expect(store.get("job-1")).toMatchObject({
          continuedBy: "job-2",
          messages: [{ key: "A", delivery: "follow-up", jobId: "job-2" }, {
            key: "B",
            delivery: "pending",
            jobId: "job-2",
          }],
        });
        expect(store.get("job-2")).toMatchObject({
          continues: "job-1",
          openedBy: { key: "A" },
          messages: [{ key: "B" }],
        });
        store.claimNext();
        expect(store.takeMessages("job-2", 1)).toEqual(["B"]);
      } finally {
        store.close();
      }
    });

    it("mints an intent over a job's task when its context carries a direct command, and none without one", async () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "commanded", {
          ...request(),
          ...SESSIONS,
          context: { directCommand: { person: PERSON } },
        });
        store.enqueue("cfs:weaver", "ask", "plain", request());

        const intent = store.get("job-1")?.authorizedBy ?? "";
        expect(intent).toMatch(/^intent_[0-9a-f]{24}$/);
        expect(store.intent(intent)).toEqual({
          id: intent,
          person: PERSON,
          promptDigest: await digestOf(request().task),
          mintedAt: expect.any(String),
        });
        expect(store.get("job-2")?.authorizedBy).toBeUndefined();
        expect(() =>
          store.enqueue("cfs:weaver", "ask", "malformed", {
            ...request(),
            ...SESSIONS,
            context: { directCommand: { person: "alice" }, person: PERSON },
          })
        ).toThrow("names no person");
        expect(() =>
          store.enqueue("cfs:weaver", "ask", "mismatched", {
            ...request(),
            ...SESSIONS,
            context: {
              directCommand: { person: PERSON },
              person: "did:key:zSomeoneElse",
            },
          })
        ).toThrow("names another person");
        expect(store.list(10)).toHaveLength(2);
      } finally {
        store.close();
      }
    });

    describe("openBrowsingScope()", () => {
      const shop = { name: "site-1", site: "https://shop.example" };
      const bank = { name: "site-2", site: "https://bank.example" };

      /** Opens a scope that no job holds already, and hands it to `use`. */
      const holding = <T>(
        store: LocalJobStore,
        scope: string,
        use: (record: BrowsingScopeRecord) => T,
        person = PERSON,
      ): T => {
        using record = store.openBrowsingScope(person, scope);
        return use(record);
      };

      it("keeps each person's scopes for their later jobs: the open sessions, and labels that only grow", () => {
        const store = openStore();
        try {
          holding(store, "want-1", (record) => {
            record.join("site-1", ["early"]);
            record.opened(shop);
            record.opened(bank);
            record.join("site-1", [{ anyOf: ["b", "a"] }, "c"]);
            record.join("site-2", ["e"]);
            record.join("web-1", ["f"]);
            record.join(undefined, ["d"]);
            record.closed("site-2");
            record.join("site-2", ["g"]);
          });
          holding(store, "want-1", (record) => {
            record.join("site-1", [{ anyOf: ["a", "b"] }]);

            expect(record.sessions()).toEqual([shop]);
            expect(record.labelOf("site-1")).toEqual([
              "early",
              normalizeClause({ anyOf: ["a", "b"] }),
              "c",
            ]);
            expect(record.labelOf(undefined)).toEqual(["d"]);
            expect(record.labelOf("site-2")).toEqual([]);
            expect(record.labelOf("web-1")).toEqual([]);
          });
          for (
            const [scope, person] of [
              ["want-2", PERSON],
              ["want-1", "did:key:zSomeoneElse"],
            ]
          ) {
            holding(store, scope, (record) => {
              expect(record.sessions()).toEqual([]);
              expect(record.labelOf(undefined)).toEqual([]);
            }, person);
          }
        } finally {
          store.close();
        }
      });

      it("is shared by the jobs that hold it at once, with the labels of the sessions any of them closed, until the last lets go", () => {
        const store = openStore();
        try {
          const second = store.openBrowsingScope(PERSON, "want-1");
          holding(store, "want-1", (first) => {
            first.opened(shop);
            first.join("site-1", ["a"]);
            first.closed("site-1");
          });

          expect(second.labelOf("site-1")).toEqual(["a"]);
          expect(second.sessions()).toEqual([]);
          second[Symbol.dispose]();
          holding(store, "want-1", (third) => {
            expect(third.labelOf("site-1")).toEqual([]);
          });
        } finally {
          store.close();
        }
      });

      it("keeps a scope however long its record grows, and writes nothing for one that has not changed", async () => {
        const dir = await Deno.makeTempDir({ prefix: "local-jobs-store-" });
        const path = join(dir, "jobs.sqlite");
        const store = LocalJobStore.open(path);
        const database = new Database(path);
        const version = () =>
          database.prepare("PRAGMA data_version").get() as {
            data_version: number;
          };
        try {
          const long = "x".repeat(1 << 21);
          holding(store, "want-1", (record) => {
            record.opened(shop);
            record.join(undefined, [long]);
          });
          holding(store, "want-1", (record) => {
            const before = version();
            record.join(undefined, [long]);
            record.join("site-1", []);

            expect(version()).toEqual(before);
            record.join("site-1", ["a"]);
            expect(version()).not.toEqual(before);
          });
          holding(store, "want-1", (record) => {
            expect(record.sessions()).toEqual([shop]);
            expect(record.labelOf(undefined)).toEqual([long]);
            expect(record.labelOf("site-1")).toEqual(["a"]);
          });
        } finally {
          database.close();
          store.close();
          await Deno.remove(dir, { recursive: true });
        }
      });

      it("keeps every one of a person's scopes, however many there are", () => {
        const store = openStore();
        try {
          holding(store, "want-1", (record) => record.opened(shop));
          for (let index = 0; index < 101; index += 1) {
            holding(
              store,
              `want-${index + 2}`,
              (record) => record.opened(bank),
            );
          }
          holding(store, "want-1", (record) => {
            expect(record.sessions()).toEqual([shop]);
          });
        } finally {
          store.close();
        }
      });

      it("writes what a write that failed left out with the next", async () => {
        const dir = await Deno.makeTempDir({ prefix: "local-jobs-store-" });
        const path = join(dir, "jobs.sqlite");
        const store = LocalJobStore.open(path);
        const database = new Database(path);
        try {
          holding(store, "want-1", (record) => {
            record.opened(shop);
            database.exec(
              "CREATE TRIGGER failing BEFORE INSERT ON browsing_scopes BEGIN SELECT RAISE(ABORT, 'full'); END",
            );
            expect(() => record.join("site-1", ["a"])).toThrow("full");
            database.exec("DROP TRIGGER failing");
            record.join("site-1", ["a"]);
          });
          holding(store, "want-1", (record) => {
            expect(record.labelOf("site-1")).toEqual(["a"]);
          });
        } finally {
          database.close();
          store.close();
          await Deno.remove(dir, { recursive: true });
        }
      });
    });

    it("keeps that a job browses, and says nothing of one that does not", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "browses", request());
        store.enqueue("cfs:weaver", "ask", "ordinary", request());

        store.recordBrowses("job-1");

        expect(store.get("job-1")?.browses).toBe(true);
        expect(store.get("job-2")).not.toHaveProperty("browses");
      } finally {
        store.close();
      }
    });

    it("lists the receipts of a job that has any, though it never started a browsing run, and none of one that has none", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "refused", request());
        store.enqueue("cfs:weaver", "ask", "quiet", request());
        store.claimNext();
        store.claimNext();
        const receipt = {
          type: "start",
          task: "Find blue socks.",
          outcome: "refused",
        };

        store.report("job-1", "receipt", receipt);

        expect(store.get("job-1")?.receipts).toEqual([receipt]);
        expect(store.get("job-1")).not.toHaveProperty("browses");
        expect(store.get("job-2")).not.toHaveProperty("receipts");
      } finally {
        store.close();
      }
    });

    it("lists a job's passages as they were stored, one kept before passages carried their page's address beside one that carries it", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "cited", request());
        store.claimNext();
        const earlier = {
          ref: "passage-1",
          site: "https://dentists.example",
          text: "Dr. Lee, 1 Main St",
          label: { confidentiality: [] },
        };
        const later = {
          ...earlier,
          ref: "passage-2",
          label: {
            confidentiality: [],
            integrity: [{
              type: "https://commonfabric.org/cfc/atom/browser/BrowserObserved",
              view: "passage",
              viewDigest: "sha256:text",
              site: "https://dentists.example",
              credentialed: false,
              observedAt: "2026-12-15T10:00:00.000Z",
              harness: {
                type: "https://commonfabric.org/cfc/atom/Builtin",
                name: "browser-passage-v1",
              },
            }],
          },
          address: {
            url: "https://dentists.example/near",
            label: { confidentiality: [] },
          },
        };

        store.report("job-1", "passage", earlier);
        store.report("job-1", "passage", later);

        expect(store.get("job-1")?.passages).toEqual([earlier, later]);
      } finally {
        store.close();
      }
    });

    it("gives a follow-up job the intent minted over the message that opened it, and neither the earlier task's command nor its grant", async () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "initial", {
          ...request(),
          ...SESSIONS,
          context: {
            directCommand: { person: PERSON },
            standingGrants: [{ want: "want-1", text: "reorder socks" }],
            person: PERSON,
          },
        });
        store.claimNext();
        const accepted = store.acceptMessage("job-1", {
          ...body("A"),
          directCommand: { person: PERSON },
        });
        store.finish("job-1", { state: "completed", recordedRun: true });

        const followUp = store.get("job-2");
        const intent = followUp?.authorizedBy ?? "";
        expect(intent).not.toBe(store.get("job-1")?.authorizedBy);
        expect(accepted).toMatchObject({ message: { authorizedBy: intent } });
        expect(store.intent(intent)?.promptDigest).toBe(await digestOf("A"));
        expect(followUp?.request.context).toEqual({ person: PERSON });
      } finally {
        store.close();
      }
    });

    it("opens a follow-up job for the same person with no intent from a message without a direct command", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "initial", {
          ...request(),
          ...SESSIONS,
          context: { directCommand: { person: PERSON } },
        });
        store.claimNext();
        accept(store, "job-1", "A");
        store.finish("job-1", { state: "completed", recordedRun: true });

        expect(store.get("job-1")?.authorizedBy).toBeDefined();
        expect(store.get("job-2")?.authorizedBy).toBeUndefined();
        expect(store.get("job-2")?.request.context).toEqual({ person: PERSON });
      } finally {
        store.close();
      }
    });

    it("refuses a message whose direct command names someone other than the job's person, recording nothing under its key, and takes one for a job that names nobody", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "theirs", {
          ...request(),
          ...SESSIONS,
          context: { person: PERSON },
        });
        store.enqueue("cfs:weaver", "ask", "nobodys", request());
        store.claimNext();
        const command = { directCommand: { person: "did:key:zSomeoneElse" } };

        expect(store.acceptMessage("job-1", { ...body("A"), ...command }))
          .toMatchObject({ code: "another_person" });
        expect(store.acceptMessage("job-2", { ...body("B"), ...command }))
          .toMatchObject({ created: true });
        expect(
          store.acceptMessage("job-1", {
            ...body("A"),
            directCommand: { person: PERSON },
          }),
        ).toMatchObject({ created: true });
      } finally {
        store.close();
      }
    });

    it("reads no consent of a job or a message whose host keeps no sessions, as before sessions", () => {
      for (const browserHost of [undefined, {}, { sessions: false }]) {
        const store = openStore();
        const context = {
          directCommand: { person: PERSON, extra: 1 },
          standingGrants: [{ want: "want-1", text: "reorder socks" }],
          person: "did:key:zSomeoneElse",
        };
        try {
          const { job } = added(
            store.enqueue("cfs:weaver", "ask", "initial", {
              ...request(),
              ...(browserHost !== undefined ? { browserHost } : {}),
              context,
            }),
          );
          store.claimNext();
          const body = (person: string) => ({
            caller: "cfs:weaver",
            idempotencyKey: "A",
            message: "A",
            directCommand: { person },
          });
          const first = store.acceptMessage(job.id, body(PERSON));
          const again = store.acceptMessage(job.id, body("did:key:zAnother"));
          store.finish(job.id, {
            state: "completed",
            recordedRun: true,
            report: { runRef: "/runs/first" },
          });
          const followUp = store.get(store.get(job.id)!.continuedBy!)!;

          expect(first).toMatchObject({ created: true });
          expect(again).toMatchObject({ created: false });
          for (const each of [store.get(job.id)!, followUp]) {
            expect(each.authorizedBy).toBeUndefined();
            expect(each.messages[0]?.authorizedBy).toBeUndefined();
            expect(each.request.context).toEqual(context);
            expect(each).not.toHaveProperty("receipts");
            expect(each).not.toHaveProperty("readsConsent");
          }
        } finally {
          store.close();
        }
      }
      // The same context, where the host keeps sessions, is refused.
      const store = openStore();
      try {
        expect(() =>
          store.enqueue("cfs:weaver", "ask", "initial", {
            ...request(),
            ...SESSIONS,
            context: {
              directCommand: { person: PERSON, extra: 1 },
              person: "did:key:zSomeoneElse",
            },
          })
        ).toThrow("names no person");
      } finally {
        store.close();
      }
    });

    it("refuses a retry that vouches for a message the first did not, and takes one that vouches as the first did or for a message a runner that predates sessions accepted", () => {
      const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
      try {
        const store = LocalJobStore.open(path);
        const { job } = added(
          store.enqueue("cfs:weaver", "ask", "initial", {
            ...request(),
            ...SESSIONS,
            context: { person: PERSON },
          }),
        );
        store.claimNext();
        const vouched = { ...body("A"), directCommand: { person: PERSON } };
        store.acceptMessage(job.id, body("A"));
        store.acceptMessage(job.id, body("B"));

        expect(store.acceptMessage(job.id, vouched)).toMatchObject({
          code: "idempotency_conflict",
        });
        expect(store.acceptMessage(job.id, body("A"))).toMatchObject({
          created: false,
        });
        store.close();
        const database = new Database(path);
        database.exec(
          "UPDATE messages SET reads_consent = 0 WHERE idempotency_key = 'B'",
        );
        database.close();
        const after = LocalJobStore.open(path);
        expect(
          after.acceptMessage(job.id, {
            ...body("B"),
            directCommand: { person: PERSON },
          }),
        ).toMatchObject({ created: false });
        after.close();
      } finally {
        Deno.removeSync(path);
      }
    });

    it("hands a running job each message with the intent minted over it, takes the key again with the same command, and refuses it with another", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "initial", {
          ...request(),
          ...SESSIONS,
          context: { person: PERSON },
        });
        store.claimNext();
        const first = store.acceptMessage("job-1", {
          ...body("A"),
          directCommand: { person: PERSON },
        });
        accept(store, "job-1", "B");
        const same = store.acceptMessage("job-1", {
          ...body("A"),
          directCommand: { person: PERSON },
        });
        const others = [
          store.acceptMessage("job-1", {
            ...body("A"),
            directCommand: { person: "did:key:zSomeoneElse" },
          }),
          store.acceptMessage("job-1", body("A")),
        ];

        const intent = "message" in first ? first.message.authorizedBy : "";
        expect(intent).toMatch(/^intent_[0-9a-f]{24}$/);
        expect(store.takeMessages("job-1", 2, () => true)).toEqual([
          { content: "A", authorizedBy: intent },
          "B",
        ]);
        expect(same).toMatchObject({ created: false });
        for (const other of others) {
          expect(other).toMatchObject({ code: "idempotency_conflict" });
        }
      } finally {
        store.close();
      }
    });

    it("notifies both listeners in per-job sequence order across reentrant writes", () => {
      const store = openStore();
      const first: [string, LocalJobEvent][] = [];
      const second: [string, LocalJobEvent][] = [];
      let claimed: string | undefined;
      let taken: string[] | undefined;
      try {
        store.subscribe((id, event) => {
          first.push([id, event]);
          if (
            event.kind === "state" && event.body.state === "queued" &&
            store.get(id)?.continues === "job-1"
          ) {
            claimed = store.claimNext()?.id;
            taken = store.takeMessages(id, 1);
            store.finish(id, { state: "completed", recordedRun: true });
          }
        });
        store.subscribe((id, event) => second.push([id, event]));
        store.enqueue("cfs:weaver", "ask", "initial", request());
        store.claimNext();
        accept(store, "job-1", "A");
        accept(store, "job-1", "B");
        accept(store, "job-1", "C");

        store.finish("job-1", { state: "completed", recordedRun: true });

        expect(claimed).toBe("job-2");
        expect(taken).toEqual(["B", "C"]);
        expect(store.get("job-2")?.state).toBe("completed");
        expect(first).toEqual(second);
        for (const seen of [first, second]) {
          for (const id of ["job-1", "job-2"]) {
            expect(seen.filter(([job]) => job === id).map(([, event]) => event))
              .toEqual(store.events(id));
          }
        }
        expect(
          store.events("job-2").map((event) =>
            event.body.delivery ?? event.body.state
          ),
        ).toEqual([
          "queued",
          "pending",
          "pending",
          "running",
          "delivered",
          "delivered",
          "completed",
        ]);
      } finally {
        store.close();
      }
    });

    it("notifies nothing on rollback and only committed events on the next write", () => {
      let fail = false;
      let clockCalls = 0;
      const store = LocalJobStore.open(":memory:", {
        now: () => {
          if (fail && ++clockCalls === 2) {
            throw new Error("second append failed");
          }
          return new Date("2026-10-05T12:00:00.000Z");
        },
      });
      const seen: [string, LocalJobEvent][] = [];
      try {
        const { job } = added(
          store.enqueue("cfs:weaver", "ask", "initial", request()),
        );
        store.claimNext();
        accept(store, job.id, "A");
        accept(store, job.id, "B");
        store.subscribe((id, event) => seen.push([id, event]));
        const before = store.get(job.id)!;
        const eventsBefore = store.events(job.id);

        fail = true;
        expect(() => store.takeMessages(job.id, 2)).toThrow(
          "second append failed",
        );

        expect(seen).toEqual([]);
        expect(store.get(job.id)).toEqual(before);
        expect(store.events(job.id)).toEqual(eventsBefore);

        fail = false;
        expect(store.takeMessages(job.id, 7)).toEqual(["A", "B"]);
        expect(seen).toEqual(
          store.events(job.id, before.seq).map((event) => [job.id, event]),
        );
        expect(seen.map(([, event]) => event.body)).toEqual([
          { key: "A", delivery: "delivered", turn: 7 },
          { key: "B", delivery: "delivered", turn: 7 },
        ]);
        expect(store.get(job.id)?.messages).toMatchObject([
          { key: "A", delivery: "delivered", turn: 7 },
          { key: "B", delivery: "delivered", turn: 7 },
        ]);
      } finally {
        store.close();
      }
    });

    for (const queuedC of [false, true]) {
      it(`keeps instruction replacements in separate follow-ups with C ${queuedC ? "accepted while queued" : "moved after cancellation"}`, () => {
        const store = seed();
        try {
          store.claimNext();
          accept(store, "job-1", "old");
          store.requestCancel("job-1");
          accept(store, "job-1", "A", "Framing A");
          accept(store, "job-1", "B", "Framing B");
          if (!queuedC) accept(store, "job-1", "C");
          expect(store.takeMessages("job-1", 2)).toEqual(["old"]);
          store.finish("job-1", { state: "cancelled", recordedRun: true });
          if (queuedC) accept(store, "job-1", "C");
          expect(store.get("job-2")?.request).toMatchObject({
            task: "A",
            instructions: "Framing A",
          });
          store.claimNext();
          expect(store.takeMessages("job-2", 1)).toEqual([]);
          store.finish("job-2", { state: "completed", recordedRun: true });
          expect(store.get("job-3")?.request).toMatchObject({
            task: "B",
            instructions: "Framing B",
          });
          store.claimNext();
          expect(store.takeMessages("job-3", 1)).toEqual(["C"]);
          expect(store.get("job-2")?.messages).toMatchObject([{
            key: "B",
            delivery: "follow-up",
            jobId: "job-3",
          }, { key: "C", delivery: "delivered", turn: 1, jobId: "job-3" }]);
        } finally {
          store.close();
        }
      });
    }

    it("clears the holder's post-cancel restriction when a plain message moves", () => {
      const store = seed();
      try {
        store.claimNext();
        store.requestCancel("job-1");
        accept(store, "job-1", "A");
        accept(store, "job-1", "B");
        expect(store.takeMessages("job-1", 1)).toEqual([]);
        store.finish("job-1", { state: "completed", recordedRun: true });
        store.claimNext();
        expect(store.takeMessages("job-2", 1)).toEqual(["B"]);
      } finally {
        store.close();
      }
    });

    for (
      const ending of [
        "queued cancel",
        "cancel",
        "profile failure",
        "recovery",
      ] as const
    ) {
      it(`drops waiting messages before the terminal event on ${ending}`, () => {
        const store = seed();
        try {
          if (ending !== "queued cancel") store.claimNext();
          accept(store, "job-1", "A");
          const seen: LocalJobEvent[] = [];
          store.subscribe((id, event) => {
            if (id === "job-1") seen.push(event);
          });
          if (ending === "queued cancel") store.requestCancel("job-1");
          else if (ending === "cancel") {
            store.requestCancel("job-1");
            accept(store, "job-1", "B");
            store.finish("job-1", { state: "cancelled" });
          } else if (ending === "recovery") store.recover();
          else {store.finish("job-1", {
              state: "failed",
              errorCode: "PROFILE_UNAVAILABLE",
            });}
          const reason = ending.includes("cancel")
            ? "cancelled"
            : ending === "recovery"
            ? "interrupted"
            : "not_continuable";
          expect(store.get("job-1")?.messages).toMatchObject([
            { key: "A", delivery: "dropped", reason },
            ...(ending === "cancel"
              ? [{ key: "B", delivery: "dropped", reason: "not_continuable" }]
              : []),
          ]);
          expect(seen).toEqual(
            store.events("job-1", ending === "queued cancel" ? 2 : 3),
          );
          expect(seen.at(-1)?.kind).toBe("state");
          expect(
            seen.slice(0, -1).filter((event) => event.kind === "message").at(-1)
              ?.body.delivery,
          ).toBe("dropped");
          expect(store.list(10)).toHaveLength(1);
        } finally {
          store.close();
        }
      });
    }

    it("keeps accepted messages, lineage and replay across a reopen", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-messages-" });
      const path = join(dir, "jobs.sqlite");
      let store = LocalJobStore.open(path);
      try {
        const id =
          added(store.enqueue("cfs:weaver", "ask", "initial", request())).job
            .id;
        store.claimNext();
        accept(store, id, "A");
        accept(store, id, "B");
        store.finish(id, { state: "completed", recordedRun: true });
        const view = store.get(id);
        const events = store.events(id);
        store.close();
        store = LocalJobStore.open(path);
        expect(store.get(id)).toEqual(view);
        expect(store.acceptMessage(id, body("A")))
          .toMatchObject({
            created: false,
            message: { delivery: "follow-up" },
            job: { continues: id },
          });
        expect(store.events(id)).toEqual(events);
        store.claimNext();
        expect(store.takeMessages(view!.continuedBy!, 1)).toEqual(["B"]);
      } finally {
        store.close();
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("opens an existing store without continuation columns idempotently", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-migrate-" });
      const path = join(dir, "jobs.sqlite");
      try {
        const legacy = new Database(path);
        legacy.exec(`CREATE TABLE jobs (
          id TEXT PRIMARY KEY, caller TEXT NOT NULL, profile TEXT NOT NULL,
          idempotency_key TEXT NOT NULL, request_json TEXT NOT NULL, state TEXT NOT NULL,
          cancel_requested_at TEXT, attempt INTEGER NOT NULL DEFAULT 0,
          result_json TEXT, error_code TEXT, report_json TEXT, created_at TEXT NOT NULL,
          started_at TEXT, finished_at TEXT, UNIQUE(caller, idempotency_key)
        );`);
        legacy.prepare(
          `INSERT INTO jobs (id, caller, profile, idempotency_key, request_json, state, created_at)
          VALUES ('old', 'cfs:weaver', 'ask', 'old-key', :request, 'completed', '2026-01-01')`,
        ).run({ request: JSON.stringify(request()) });
        legacy.exec(`CREATE TABLE messages (
          seq INTEGER PRIMARY KEY, caller TEXT NOT NULL, idempotency_key TEXT NOT NULL,
          target TEXT NOT NULL REFERENCES jobs(id), message TEXT NOT NULL, instructions TEXT,
          accepted_at TEXT NOT NULL, holder TEXT NOT NULL REFERENCES jobs(id),
          delivery TEXT NOT NULL, turn INTEGER, reason TEXT,
          opened_job TEXT REFERENCES jobs(id), after_cancel INTEGER NOT NULL DEFAULT 0,
          UNIQUE(caller, idempotency_key)
        );
        INSERT INTO messages(caller, idempotency_key, target, message, accepted_at, holder, delivery, turn)
        VALUES ('cfs:weaver', 'legacy-message', 'old', 'Legacy message', '2026-01-01', 'old', 'delivered', 1);`);
        legacy.close();
        for (let opening = 0; opening < 2; opening++) {
          const store = LocalJobStore.open(path);
          try {
            expect(store.get("old")).toMatchObject({
              state: "completed",
              request: request(),
              messages: [],
            });
            expect(store.acceptMessage("old", body("A")))
              .toMatchObject({ code: "not_continuable" });
            expect(store.acceptMessage("old", {
              caller: "cfs:weaver",
              idempotencyKey: "legacy-message",
              message: "Legacy message",
            })).toMatchObject({
              created: false,
              message: { delivery: "delivered", turn: 1 },
            });
            if (opening === 0) {
              const pending =
                added(store.enqueue("test", "ask", "running", request())).job;
              store.claimNext();
              store.recordRunRoot(pending.id, "/recorded/harness-run");
            }
            expect(store.runningRuns()).toEqual([{
              id: expect.any(String),
              runRoot: "/recorded/harness-run",
            }]);
          } finally {
            store.close();
          }
        }
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("replays a dropped message after recovery without appending events", () => {
      const store = seed();
      try {
        store.claimNext();
        accept(store, "job-1", "A");
        store.recover();
        const events = store.events("job-1");
        expect(store.acceptMessage("job-1", body("A")))
          .toMatchObject({
            created: false,
            message: { delivery: "dropped", reason: "interrupted" },
            job: { state: "interrupted" },
          });
        expect(store.events("job-1")).toEqual(events);
      } finally {
        store.close();
      }
    });
  });

  describe("payment card numbers in the person's words", () => {
    const CARD = "4111 1111 1111 1111";
    const DESCRIBED = "[the payment card number the person wrote, ending 1111]";
    const SHAPED_DESCRIBED =
      "[the payment card number the person wrote, ending 4242]";
    const paying = (card = CARD): LocalJobRequest => ({
      ...request(`buy socks with ${card}`),
      ...SESSIONS,
      instructions: `the person said earlier: ${card}`,
      context: { directCommand: { person: PERSON } },
    });

    it("gives the harness a job's number, and a message's, while the job runs, and only its description once the job ends, however it ends", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.enqueue("cfs:weaver", "ask", "b", paying());
        store.enqueue("cfs:weaver", "ask", "c", paying());
        store.claimNext();
        store.acceptMessage("job-1", {
          caller: "cfs:weaver",
          idempotencyKey: "m",
          message: `use ${CARD}`,
        });
        store.takeMessages("job-1", 1);
        const whileRunning = store.get("job-1")!;
        const written = store.asWritten(whileRunning);
        store.finish("job-1", { state: "completed" });
        store.requestCancel("job-2");
        store.claimNext();
        store.recover();

        expect(whileRunning.request.task).toBe(`buy socks with ${DESCRIBED}`);
        expect(written.request.task).toContain(CARD);
        expect(store.asWritten(store.get("job-1")!).request.task).toBe(
          `buy socks with ${DESCRIBED}`,
        );
        expect(store.get("job-3")?.request.task).toBe(
          `buy socks with ${DESCRIBED}`,
        );
        for (const id of ["job-1", "job-2", "job-3"]) {
          const job = store.get(id);
          expect(job?.state).not.toBe("running");
          expect(JSON.stringify(job)).not.toMatch(/4111 ?1111/);
          expect(job?.request.instructions).toBe(
            `the person said earlier: ${DESCRIBED}`,
          );
        }
        expect(store.get("job-1")?.messages.map((held) => held.message))
          .toEqual([`use ${DESCRIBED}`]);
        expect(JSON.stringify(store.events("job-1"))).not.toMatch(/4111 ?1111/);
      } finally {
        store.close();
      }
    });

    it("writes no number to the database, gives the harness a job's and a message's while the store's process lives, and none to a job that outlives it", () => {
      const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
      try {
        const store = LocalJobStore.open(path);
        const { job } = added(
          store.enqueue("cfs:weaver", "ask", "a", paying()),
        );
        const queued = added(
          store.enqueue("cfs:weaver", "ask", "b", paying()),
        ).job;
        const running = store.asWritten(store.claimNext()!);
        store.acceptMessage(job.id, {
          caller: "cfs:weaver",
          idempotencyKey: "m",
          message: `use ${CARD}`,
        });
        const taken = store.takeMessages(job.id, 1);
        const database = new Database(path);
        const stored = JSON.stringify([
          database.prepare("SELECT * FROM jobs").all(),
          database.prepare("SELECT * FROM messages").all(),
          database.prepare("SELECT * FROM intents").all(),
        ]);
        database.close();
        store.close();
        const reopened = LocalJobStore.open(path);
        reopened.recover();
        const outlived = reopened.claimNext();
        reopened.close();

        expect(running.id).toBe(job.id);
        expect(running.request.task).toBe(`buy socks with ${CARD}`);
        expect(running.request.instructions).toBe(
          `the person said earlier: ${CARD}`,
        );
        expect(taken).toEqual([`use ${CARD}`]);
        expect(stored).toContain(DESCRIBED);
        expect(stored).not.toContain(CARD);
        expect(outlived?.id).toBe(queued.id);
        expect(outlived?.request.task).toBe(`buy socks with ${DESCRIBED}`);
      } finally {
        Deno.removeSync(path);
      }
    });

    it("writes a number a model or a command repeats described, in text, outputs, errors, results, reports and a need's words in evidence, and ids, codes, labels and digests shaped like one as they are", () => {
      const shaped = "4242424242424242";
      // The SHA-256 digest of "receipt 1443" holds 41510699825715689, which
      // passes the Luhn check, between the letters f and a.
      const digest =
        "c3735d86f55b599c3e1979c95b6a622f41510699825715689aaef8455fbc0daa";
      const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
      try {
        const store = LocalJobStore.open(path);
        const { job } = added(
          store.enqueue("cfs:weaver", "ask", "a", request()),
        );
        const failing = added(
          store.enqueue("cfs:weaver", "ask", "b", request()),
        ).job;
        store.claimNext();
        const label = { confidentiality: [[{ type: "Intent", id: shaped }]] };
        store.report(job.id, "text", { turn: 1, text: `paid ${CARD}`, label });
        store.report(job.id, "command", {
          command: `run-${shaped}`,
          ok: false,
          child: { childRunId: shaped },
          code: shaped,
          outputs: { note: [`card ${CARD}`], cards: { [CARD]: "spare" } },
          error: `refused ${CARD}`,
        });
        store.report(job.id, "receipt", {
          type: "action",
          id: shaped,
          goal: `pay with ${CARD}`,
          consent: `intent_${shaped}`,
          proposalDigest: shaped,
          evidence: [{
            type: "https://commonfabric.org/cfc/atom/browser/NeedReleased",
            need: { what: `the card ${CARD}` },
            valueDigest: digest,
          }],
        });
        store.finish(job.id, {
          state: "completed",
          result: { answer: `paid ${CARD}`, id: shaped },
          report: { note: `paid ${CARD}`, resultLabel: label, runRef: shaped },
        });
        store.claimNext();
        store.finish(failing.id, {
          state: "failed",
          errorCode: "INVALID_RESULT",
          errorDetail: `result names ${CARD}`,
        });
        store.close();
        const database = new Database(path);
        const stored = JSON.stringify([
          database.prepare("SELECT * FROM jobs").all(),
          database.prepare("SELECT * FROM job_events").all(),
        ]);
        database.close();

        expect(stored).not.toContain(CARD);
        for (
          const text of [
            `paid ${DESCRIBED}`,
            `card ${DESCRIBED}`,
            `refused ${DESCRIBED}`,
            `pay with ${DESCRIBED}`,
            `the card ${DESCRIBED}`,
            `result names ${DESCRIBED}`,
            `"cards\\":{\\"${DESCRIBED}\\":\\"spare`,
          ]
        ) {
          expect([text, stored.includes(text)]).toEqual([text, true]);
        }
        for (
          const kept of [
            `"command\\":\\"run-${shaped}`,
            `"childRunId\\":\\"${shaped}`,
            `"code\\":\\"${shaped}`,
            `"id\\":\\"${shaped}`,
            `"consent\\":\\"intent_${shaped}`,
            `"proposalDigest\\":\\"${shaped}`,
            `"valueDigest\\":\\"${digest}`,
            `"runRef\\":\\"${shaped}`,
          ]
        ) {
          expect([kept, stored.includes(kept)]).toEqual([kept, true]);
        }
        expect(stored).toContain(`\\"answer\\":\\"paid ${DESCRIBED}`);
        expect(stored).toContain(`\\"id\\":\\"${SHAPED_DESCRIBED}`);
      } finally {
        Deno.removeSync(path);
      }
    });

    it("describes on opening each number a store written by an older runner holds, and leaves ids shaped like one, and a store that holds none, as they are", () => {
      const shaped = "4242424242424242";
      const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
      try {
        const store = LocalJobStore.open(path, { newId: () => "job-1" });
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.claimNext();
        store.finish("job-1", { state: "completed", recordedRun: true });
        store.close();
        const older = new Database(path);
        // A store an older runner wrote records no pass.
        older.exec("DROP TABLE IF EXISTS passes");
        older.prepare(
          "UPDATE jobs SET request_json = :request, result_json = :result, report_json = :report",
        ).run({
          request: JSON.stringify({
            task: `buy socks with ${CARD}`,
            context: { wants: [shaped], standingGrants: [{ text: CARD }] },
          }),
          result: JSON.stringify({ answer: `paid ${CARD}` }),
          report: JSON.stringify({ note: `paid ${CARD}`, runRef: shaped }),
        });
        older.prepare(
          "INSERT INTO job_events (job_id, seq, at, kind, body_json) VALUES ('job-1', 99, 'then', 'text', :body)",
        ).run({ body: JSON.stringify({ text: `paid ${CARD}`, id: shaped }) });
        older.prepare(
          `INSERT INTO messages (caller, idempotency_key, target, message,
          instructions, attachments_json, accepted_at, holder, delivery)
          VALUES ('cfs:weaver', 'm', 'job-1', :message, :instructions,
          :attachments, 'then', 'job-1', 'rejected')`,
        ).run({
          message: `use ${CARD}`,
          instructions: `card ${CARD}`,
          attachments: JSON.stringify({
            quotedContext: { form: CARD },
            inputs: { moon: `of:${shaped}` },
          }),
        });
        older.prepare(
          "INSERT INTO wants (person, want, live, grant_text) VALUES (:person, :want, 1, :grant)",
        ).run({ person: PERSON, want: shaped, grant: `pay with ${CARD}` });
        older.close();
        const contents = () => {
          const database = new Database(path);
          const held = JSON.stringify(
            ["jobs", "job_events", "messages", "wants"].map((table) =>
              database.prepare(`SELECT * FROM ${table}`).all()
            ),
          );
          database.close();
          return held;
        };
        LocalJobStore.open(path).close();
        const opened = contents();
        LocalJobStore.open(path).close();

        expect(opened).not.toContain(CARD);
        for (
          const text of [
            `buy socks with ${DESCRIBED}`,
            `"text\\":\\"${DESCRIBED}`,
            `paid ${DESCRIBED}`,
            `use ${DESCRIBED}`,
            `card ${DESCRIBED}`,
            `"form\\":\\"${DESCRIBED}`,
            `pay with ${DESCRIBED}`,
          ]
        ) {
          expect([text, opened.includes(text)]).toEqual([text, true]);
        }
        for (
          const kept of [
            `"wants\\":[\\"${shaped}`,
            `"runRef\\":\\"${shaped}`,
            `"id\\":\\"${shaped}`,
            `of:${shaped}`,
            `"want":"${shaped}"`,
          ]
        ) {
          expect([kept, opened.includes(kept)]).toEqual([kept, true]);
        }
        expect(contents()).toBe(opened);
      } finally {
        Deno.removeSync(path);
      }
    });

    it("retakes on opening the digest of each intent a store written by an older runner holds, over the words of the job or the message it authorizes as described", async () => {
      const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
      try {
        const store = LocalJobStore.open(path, { newId: () => "job-1" });
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.claimNext();
        const accepted = store.acceptMessage("job-1", {
          caller: "cfs:weaver",
          idempotencyKey: "m",
          message: `use ${CARD}`,
          directCommand: { person: PERSON },
        });
        const intents = {
          job: store.get("job-1")!.authorizedBy!,
          message: "message" in accepted ? accepted.message.authorizedBy! : "",
        };
        store.close();
        const older = new Database(path);
        older.exec("DROP TABLE IF EXISTS passes");
        older.prepare(
          "UPDATE jobs SET request_json = json_set(request_json, '$.task', :task)",
        ).run({ task: `buy socks with ${CARD}` });
        older.prepare("UPDATE messages SET message = :message").run({
          message: `use ${CARD}`,
        });
        const digestAs = older.prepare(
          "UPDATE intents SET prompt_digest = :digest WHERE id = :id",
        );
        digestAs.run({
          id: intents.job,
          digest: await digestOf(`buy socks with ${CARD}`),
        });
        digestAs.run({
          id: intents.message,
          digest: await digestOf(`use ${CARD}`),
        });
        older.close();

        const opened = LocalJobStore.open(path);
        try {
          expect(opened.intent(intents.job)?.promptDigest).toBe(
            await digestOf(`buy socks with ${DESCRIBED}`),
          );
          expect(opened.intent(intents.message)?.promptDigest).toBe(
            await digestOf(`use ${DESCRIBED}`),
          );
        } finally {
          opened.close();
        }
      } finally {
        Deno.removeSync(path);
      }
    });

    it("describes the numbers in a store's rows on its first opening alone, so a row written as it is afterwards stays so through a second", () => {
      const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
      const result = () => {
        const database = new Database(path);
        const held = database.prepare("SELECT result_json FROM jobs").value<
          [string]
        >()![0];
        database.close();
        return held;
      };
      const writeResult = () => {
        const database = new Database(path);
        database.prepare("UPDATE jobs SET result_json = :result").run({
          result: JSON.stringify({ answer: `paid ${CARD}` }),
        });
        database.close();
      };
      try {
        const store = LocalJobStore.open(path, { newId: () => "job-1" });
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.close();
        writeResult();
        const older = new Database(path);
        older.exec("DROP TABLE IF EXISTS passes");
        older.close();

        LocalJobStore.open(path).close();
        expect(result()).toBe(JSON.stringify({ answer: `paid ${DESCRIBED}` }));
        writeResult();
        LocalJobStore.open(path).close();
        expect(result()).toBe(JSON.stringify({ answer: `paid ${CARD}` }));
      } finally {
        Deno.removeSync(path);
      }
    });

    it("lists the jobs whose context holds a value shaped like a number, as stored described or as written, and no other", () => {
      const shaped = "4242 4242 4242 4242";
      const store = openStore();
      try {
        const contexts: [string, unknown][] = [
          ["order", { order: shaped }],
          ["listed", { order: [shaped] }],
          ["want", { wants: [shaped] }],
          ["other", { order: "4000 0000 0000 0002" }],
        ];
        for (const [key, context] of contexts) {
          store.enqueue("cfs:weaver", "ask", key, { ...request(), context });
        }
        const listed = (contextKey: string, contextValue: string) =>
          store.list(10, { contextKey, contextValue }).map((job) =>
            job.idempotencyKey
          );

        expect(listed("order", shaped)).toEqual(["listed", "order"]);
        expect(listed("wants", shaped)).toEqual(["want"]);
        expect(listed("order", "4000 0000 0000 0002")).toEqual(["other"]);
        expect(listed("order", "4242")).toEqual([]);
      } finally {
        store.close();
      }
    });

    it("lists, by either of two context values shaped like numbers that end in the same four digits, the jobs that hold both, since it stores each described", () => {
      const store = openStore();
      try {
        for (
          const [key, order] of [
            ["visa", CARD],
            ["alike", "4000 0000 0006 1111"],
            ["other", "4000 0000 0000 0002"],
          ]
        ) {
          store.enqueue("cfs:weaver", "ask", key, {
            ...request(),
            context: { order },
          });
        }
        const listed = (contextValue: string) =>
          store.list(10, { contextKey: "order", contextValue }).map((job) =>
            job.idempotencyKey
          ).sort();

        expect(store.get("job-1")?.request.context).toEqual({
          order: DESCRIBED,
        });
        expect(listed(CARD)).toEqual(["alike", "visa"]);
        expect(listed("4000 0000 0006 1111")).toEqual(["alike", "visa"]);
        expect(listed("4000 0000 0000 0002")).toEqual(["other"]);
      } finally {
        store.close();
      }
    });

    it("stores an id, a want, an input and an attachment shaped like a number as they are, and describes the number in the person's words", () => {
      const shaped = "4242424242424242";
      const ids = [`job-${shaped}`, "job-5555555555554444"];
      const store = LocalJobStore.open(":memory:", {
        newId: () => ids.shift() ?? "job-unexpected",
      });
      try {
        store.enqueue("cfs:weaver", "ask", "a", {
          ...paying(),
          context: {
            directCommand: { person: PERSON },
            wants: [shaped],
            standingGrants: [{ want: shaped, text: `pay with ${CARD}` }],
          },
          inputs: { moon: `of:${shaped}` },
        });
        store.claimNext();
        store.finish(`job-${shaped}`, {
          state: "completed",
          recordedRun: true,
        });
        store.acceptMessage(`job-${shaped}`, {
          caller: "cfs:weaver",
          idempotencyKey: "m",
          message: `use ${CARD}`,
          foreignSpaces: { "did:key:zMoon": `https://${shaped}.example` },
        });
        store.claimNext();
        store.finish("job-5555555555554444", { state: "completed" });

        expect(store.get(`job-${shaped}`)?.request).toMatchObject({
          task: `buy socks with ${DESCRIBED}`,
          context: {
            wants: [shaped],
            standingGrants: [{ want: shaped, text: `pay with ${DESCRIBED}` }],
          },
          inputs: { moon: `of:${shaped}` },
        });
        expect(store.get("job-5555555555554444")).toMatchObject({
          request: {
            task: `use ${DESCRIBED}`,
            inputs: { moon: `of:${shaped}` },
            foreignSpaces: { "did:key:zMoon": `https://${shaped}.example` },
          },
          openedBy: {
            message: `use ${DESCRIBED}`,
            foreignSpaces: { "did:key:zMoon": `https://${shaped}.example` },
          },
        });
      } finally {
        store.close();
      }
    });

    it("describes a number in what the person's screen showed and in a context that is only metadata, less the host's keys, and gives the harness the screen only so, while it gives it the person's words as written", () => {
      const shaped = "4242424242424242";
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "a", {
          ...request(),
          context: {
            screen: [{ field: `card ${CARD}` }],
            wants: [shaped],
            browsingScope: shaped,
          },
        });
        store.enqueue("cfs:weaver", "ask", "b", {
          ...request(`pay with ${CARD}`),
          context: { order: shaped },
          quotedContext: { form: [`card ${CARD}`] },
          inputs: { moon: `of:${shaped}` },
        });
        const queued = store.asWritten(store.get("job-2")!);
        store.claimNext();
        store.finish("job-1", { state: "completed", recordedRun: true });
        store.requestCancel("job-2");
        store.acceptMessage("job-1", {
          caller: "cfs:weaver",
          idempotencyKey: "m",
          message: "now pay",
          quotedContext: { form: CARD },
        });
        const followUp = store.get("job-3")!;
        const writtenFollowUp = store.asWritten(followUp);
        const resend = (form: string) =>
          store.acceptMessage("job-1", {
            caller: "cfs:weaver",
            idempotencyKey: "m",
            message: "now pay",
            quotedContext: { form },
          });
        const alike = resend("4000 0000 0006 1111");
        const same = resend(CARD);
        store.requestCancel("job-3");

        expect(store.get("job-1")?.request.context).toEqual({
          screen: [{ field: `card ${DESCRIBED}` }],
          wants: [shaped],
          browsingScope: shaped,
        });
        expect(queued.request).toMatchObject({
          task: `pay with ${CARD}`,
          quotedContext: { form: [`card ${DESCRIBED}`] },
        });
        expect(store.get("job-2")?.request).toMatchObject({
          context: { order: SHAPED_DESCRIBED },
          quotedContext: { form: [`card ${DESCRIBED}`] },
          inputs: { moon: `of:${shaped}` },
        });
        expect(writtenFollowUp.request).toMatchObject({
          task: "now pay",
          quotedContext: { form: DESCRIBED },
        });
        expect(followUp.request.quotedContext).toEqual({ form: DESCRIBED });
        expect(followUp.openedBy?.quotedContext).toEqual({ form: DESCRIBED });
        expect(store.get("job-3")?.request.quotedContext).toEqual({
          form: DESCRIBED,
        });
        expect(alike).toMatchObject({ code: "idempotency_conflict" });
        expect(same).toMatchObject({ created: false });
      } finally {
        store.close();
      }
    });

    it("keeps no words of a message whose write rolled back, so the next message takes none of them", () => {
      // The follow-up's id is taken, so the first message's write fails and
      // gives its `seq` back to the second.
      const ids = ["job-1", "job-1", "job-2"];
      const store = LocalJobStore.open(":memory:", {
        newId: () => ids.shift() ?? "job-unexpected",
      });
      try {
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.claimNext();
        store.finish("job-1", { state: "completed", recordedRun: true });
        const send = (key: string, message: string) =>
          store.acceptMessage("job-1", {
            caller: "cfs:weaver",
            idempotencyKey: key,
            message,
          });

        expect(() => send("m", `use ${CARD}`)).toThrow();
        expect(send("n", "use the card on file")).toMatchObject({
          message: { message: "use the card on file" },
          job: { id: "job-2", request: { task: "use the card on file" } },
        });
      } finally {
        store.close();
      }
    });

    it("opens the same follow-up, with the earlier job's numbers described, whether the message came before that job ended or after", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.enqueue("cfs:weaver", "ask", "b", paying());
        const send = (target: string, key: string) =>
          store.acceptMessage(target, {
            caller: "cfs:weaver",
            idempotencyKey: key,
            message: "now pay",
          });
        store.claimNext();
        send("job-1", "before");
        store.finish("job-1", { state: "completed", recordedRun: true });
        store.claimNext();
        store.finish("job-2", { state: "completed", recordedRun: true });
        send("job-2", "after");

        expect(store.get("job-3")?.continues).toBe("job-1");
        expect(store.get("job-4")?.continues).toBe("job-2");
        expect(store.get("job-3")?.request).toEqual(
          store.get("job-4")?.request,
        );
        expect(store.get("job-3")?.request.instructions).toBe(
          `the person said earlier: ${DESCRIBED}`,
        );
      } finally {
        store.close();
      }
    });

    it("keeps the words of a message that opens a follow-up until the follow-up ends", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.claimNext();
        store.finish("job-1", { state: "completed", recordedRun: true });
        store.acceptMessage("job-1", {
          caller: "cfs:weaver",
          idempotencyKey: "m",
          message: `now use ${CARD}`,
          directCommand: { person: PERSON },
        });
        const queued = store.asWritten(store.get("job-2")!);
        store.claimNext();
        store.finish("job-2", { state: "completed" });

        expect(queued.request.task).toBe(`now use ${CARD}`);
        expect(store.get("job-2")?.request.task).toBe(`now use ${DESCRIBED}`);
        expect(store.get("job-2")?.openedBy?.message).toBe(
          `now use ${DESCRIBED}`,
        );
      } finally {
        store.close();
      }
    });

    it("takes a request or message sent again after its job ended as the same, and one with another number as another", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "a", paying());
        store.claimNext();
        const message = (key: string, card: string) =>
          store.acceptMessage("job-1", {
            caller: "cfs:weaver",
            idempotencyKey: key,
            message: `use ${card}`,
          });
        message("m", CARD);
        store.finish("job-1", { state: "completed" });

        expect(store.enqueue("cfs:weaver", "ask", "a", paying()))
          .toMatchObject({ created: false });
        expect(
          store.enqueue(
            "cfs:weaver",
            "ask",
            "a",
            paying("5555 5555 5555 4444"),
          ),
        ).toHaveProperty("conflict");
        expect(message("m", CARD)).toMatchObject({ created: false });
        expect(message("m", "5555 5555 5555 4444")).toMatchObject({
          code: "idempotency_conflict",
        });
      } finally {
        store.close();
      }
    });

    describe("words whose numbers end in the same digits", () => {
      /** A number that ends as `CARD` does. */
      const ALIKE = "4000 0000 0006 1111";

      /** A request of the want `want-1`, whose grant is `text`. */
      const wanting = (text: string): LocalJobRequest => ({
        ...request(text),
        ...SESSIONS,
        context: {
          person: PERSON,
          wants: ["want-1"],
          standingGrants: [{ want: "want-1", text }],
        },
      });

      /** The grant of `want-1`, live, as `text`. */
      const grantOf = (text: string) => ({
        want: "want-1",
        person: PERSON,
        live: true,
        grant: text,
      });

      it("takes a request, a message or a grant with another number as another while the store holds the words", () => {
        const store = openStore();
        try {
          const message = (card: string) =>
            store.acceptMessage("job-1", {
              caller: "cfs:weaver",
              idempotencyKey: "m",
              message: `use ${card}`,
            });
          store.enqueue("cfs:weaver", "ask", "a", paying());
          store.enqueue("cfs:weaver", "ask", "w", wanting(`pay ${CARD}`));
          store.claimNext();
          store.claimNext();
          message(CARD);

          expect(store.enqueue("cfs:weaver", "ask", "a", paying(ALIKE)))
            .toHaveProperty("conflict");
          expect(store.enqueue("cfs:weaver", "ask", "a", paying()))
            .toMatchObject({ created: false });
          expect(message(ALIKE)).toMatchObject({
            code: "idempotency_conflict",
          });
          expect(message(CARD)).toMatchObject({ created: false });
          expect(store.wantChanged(grantOf(`pay ${ALIKE}`)).grantEnded)
            .toEqual(["job-2"]);
          expect(store.standingGrantEnded(wanting(`pay ${CARD}`))).toBe(true);
          expect(store.wantChanged(grantOf(`pay ${CARD}`)).grantEnded)
            .toEqual([]);
          expect(store.standingGrantEnded(wanting(`pay ${CARD}`))).toBe(false);
          expect(store.standingGrantEnded(wanting(`pay ${ALIKE}`))).toBe(true);
        } finally {
          store.close();
        }
      });

      it("takes a request or message with another number as another once its job has ended, its screen included, until a thousand others were sent after it", () => {
        const store = openStore();
        try {
          const asking = (card: string) =>
            store.enqueue("cfs:weaver", "ask", "a", paying(card));
          const showing = (card: string) =>
            store.enqueue("cfs:weaver", "ask", "s", {
              ...request(),
              quotedContext: { form: card },
            });
          const message = (card: string) =>
            store.acceptMessage("job-1", {
              caller: "cfs:weaver",
              idempotencyKey: "m",
              message: `use ${card}`,
            });
          asking(CARD);
          store.claimNext();
          message(CARD);
          showing(CARD);
          store.finish("job-1", { state: "completed" });
          store.requestCancel("job-2");

          expect(asking(ALIKE)).toHaveProperty("conflict");
          expect(asking(CARD)).toMatchObject({ created: false });
          expect(message(ALIKE)).toMatchObject({
            code: "idempotency_conflict",
          });
          expect(message(CARD)).toMatchObject({ created: false });
          expect(showing(ALIKE)).toHaveProperty("conflict");
          expect(showing(CARD)).toMatchObject({ created: false });
          // What the job API hands out of the first is taken as it.
          expect(asking(DESCRIBED)).toMatchObject({ created: false });

          for (let other = 0; other < 998; other++) {
            store.enqueue("cfs:weaver", "ask", `other-${other}`, paying());
          }
          expect(asking(ALIKE)).toMatchObject({ created: false });
          expect(message(ALIKE)).toMatchObject({
            code: "idempotency_conflict",
          });
        } finally {
          store.close();
        }
      });

      it("writes nothing of a request's words to the database but as described, nor any digest of them", () => {
        const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
        try {
          const rows = [CARD, ALIKE].map((card) => {
            const store = LocalJobStore.open(path, {
              newId: () => "job-1",
              now: () => new Date(0),
            });
            store.enqueue("cfs:weaver", "ask", "a", {
              ...paying(card),
              context: undefined,
            });
            store.close();
            const database = new Database(path);
            const held = database.prepare("SELECT * FROM jobs").all();
            database.exec("DELETE FROM job_events; DELETE FROM jobs");
            database.close();
            return held;
          });

          expect(rows[0]).toHaveLength(1);
          expect(rows[0]).toEqual(rows[1]);
        } finally {
          Deno.removeSync(path);
        }
      });

      it("takes a grant with another number as another while the want is live, before any job names the grant and after every job that named it has ended", () => {
        const store = openStore();
        try {
          const alikeEnded = () =>
            store.standingGrantEnded(wanting(`pay ${ALIKE}`));
          store.wantChanged(grantOf(`pay ${CARD}`));
          const beforeAnyJob = alikeEnded();
          store.enqueue("cfs:weaver", "ask", "a", wanting(`pay ${CARD}`));
          store.claimNext();
          store.finish("job-1", { state: "completed" });

          expect(beforeAnyJob).toBe(true);
          expect(alikeEnded()).toBe(true);
          expect(store.standingGrantEnded(wanting(`pay ${CARD}`))).toBe(false);
          expect(store.standingGrantEnded(wanting(`pay ${DESCRIBED}`))).toBe(
            false,
          );
        } finally {
          store.close();
        }
      });

      it("takes them as the same once the store no longer holds the words, as after a restart", () => {
        const path = Deno.makeTempFileSync({ suffix: ".sqlite" });
        try {
          const first = LocalJobStore.open(path);
          const { job } = added(
            first.enqueue("cfs:weaver", "ask", "a", paying()),
          );
          first.claimNext();
          first.acceptMessage(job.id, {
            caller: "cfs:weaver",
            idempotencyKey: "m",
            message: `use ${CARD}`,
          });
          first.wantChanged(grantOf(`pay ${CARD}`));
          first.close();
          const store = LocalJobStore.open(path);
          try {
            expect(store.enqueue("cfs:weaver", "ask", "a", paying(ALIKE)))
              .toMatchObject({ created: false });
            expect(
              store.acceptMessage(job.id, {
                caller: "cfs:weaver",
                idempotencyKey: "m",
                message: `use ${ALIKE}`,
              }),
            ).toMatchObject({ created: false });
            expect(store.standingGrantEnded(wanting(`pay ${ALIKE}`))).toBe(
              false,
            );
          } finally {
            store.close();
          }
        } finally {
          Deno.removeSync(path);
        }
      });
    });

    it("digests an intent's words with each number described, and compares a want's grant so", async () => {
      const store = openStore();
      try {
        const want = (text: string): LocalJobRequest => ({
          ...request(text),
          ...SESSIONS,
          context: {
            person: PERSON,
            wants: ["want-1"],
            standingGrants: [{ want: "want-1", text }],
          },
        });
        store.enqueue("cfs:weaver", "ask", "a", paying());
        const grant = `reorder socks with ${CARD}`;
        store.wantChanged({
          want: "want-1",
          person: PERSON,
          live: true,
          grant,
        });

        expect(store.intent(store.get("job-1")!.authorizedBy!)?.promptDigest)
          .toBe(await digestOf(`buy socks with ${DESCRIBED}`));
        expect(store.standingGrantEnded(want(grant))).toBe(false);
        expect(
          store.standingGrantEnded(
            want("reorder socks with 5555 5555 5555 4444"),
          ),
        ).toBe(true);
      } finally {
        store.close();
      }
    });
  });

  describe("wantChanged()", () => {
    const shop = { name: "site-1", site: "https://shop.example" };

    /** A job of `person`'s want `want`, in `scope`, holding the want's grant. */
    const wantJob = (
      want: string,
      scope: string | undefined,
      person = PERSON,
    ): LocalJobRequest => ({
      ...request(),
      ...SESSIONS,
      context: {
        person,
        wants: [want],
        ...(scope !== undefined ? { browsingScope: scope } : {}),
        standingGrants: [{ want, text: request().task }],
      },
    });

    /** What the command host says of `person`'s want `want`. */
    const change = (
      want: string,
      live: boolean,
      grant: string | null,
      person = PERSON,
    ) => ({ want, person, live, grant });

    /** The words of the grant every job here holds. */
    const WORDS = request().task;

    it("names the running jobs whose grant has ended, and gives every job of the want its grant only when the latest word gives it for its words", () => {
      const store = openStore();
      try {
        const add = (key: string, job: LocalJobRequest) =>
          store.enqueue("cfs:weaver", "ask", key, job);
        add("running", wantJob("want-1", "want-1"));
        add("queued", wantJob("want-1", "want-1"));
        add("other", wantJob("want-2", "want-1"));
        add("theirs", wantJob("want-1", "want-1", "did:key:zSomeoneElse"));
        add("unheard", wantJob("want-3", "want-3"));
        store.claimNext();
        const flagged = () =>
          store.list(10).filter((job) => store.standingGrantEnded(job.request))
            .map((job) => job.idempotencyKey);
        const ended = (live: boolean, grant: string | null) =>
          store.wantChanged(change("want-1", live, grant));

        expect(ended(true, WORDS)).toEqual({ grantEnded: [], scopeEnded: [] });
        expect(flagged()).toEqual([]);
        expect(ended(true, null).grantEnded).toEqual(["job-1"]);
        expect(flagged()).toEqual(["queued", "running"]);
        expect(ended(true, WORDS).grantEnded).toEqual([]);
        expect(flagged()).toEqual([]);
        expect(ended(true, "reorder wool socks").grantEnded).toEqual(["job-1"]);
        expect(flagged()).toEqual(["queued", "running"]);
        ended(true, WORDS);
        expect(ended(false, WORDS)).toEqual({
          grantEnded: ["job-1"],
          scopeEnded: [],
        });
        add("later", wantJob("want-1", "want-1"));
        expect(flagged()).toEqual(["later", "queued", "running"]);
        const next = store.claimNext();
        expect(next?.idempotencyKey).toBe("queued");
        expect(next && store.standingGrantEnded(next.request)).toBe(true);
      } finally {
        store.close();
      }
    });

    it("ends each scope whose latest job runs a want that is no longer live, and names the running jobs of those scopes", () => {
      const store = openStore();
      const sessionsOf = (scope: string, person = PERSON) => {
        using record = store.openBrowsingScope(person, scope);
        return record.sessions();
      };
      try {
        store.enqueue(
          "cfs:weaver",
          "ask",
          "first",
          wantJob("want-1", "want-1"),
        );
        store.enqueue(
          "cfs:weaver",
          "ask",
          "reply",
          wantJob("want-2", "want-1"),
        );
        store.enqueue(
          "cfs:weaver",
          "ask",
          "again",
          wantJob("want-2", "want-2"),
        );
        store.enqueue("cfs:weaver", "ask", "own", wantJob("want-3", undefined));
        store.claimNext();
        for (const scope of ["want-1", "want-2", "want-3"]) {
          using record = store.openBrowsingScope(PERSON, scope);
          record.opened(shop);
        }

        const unended = [
          store.wantChanged(change("want-1", false, null)),
          store.wantChanged(change("want-2", true, null)),
          store.wantChanged(change("want-2", false, null, "did:key:zOther")),
        ];
        const before = sessionsOf("want-1");
        const ended = store.wantChanged(change("want-2", false, null));

        expect(unended.map(({ scopeEnded }) => scopeEnded)).toEqual([
          [],
          [],
          [],
        ]);
        expect(before).toEqual([shop]);
        expect(ended).toEqual({ grantEnded: [], scopeEnded: ["job-1"] });
        expect(sessionsOf("want-1")).toEqual([]);
        expect(sessionsOf("want-2")).toEqual([]);
        expect(sessionsOf("want-3")).toEqual([shop]);
        const over = (scope: string) => store.browsingScopeEnded(PERSON, scope);
        expect([over("want-1"), over("want-2"), over("want-3")])
          .toEqual([true, true, false]);
        store.wantChanged(change("want-3", false, null));
        expect(sessionsOf("want-3")).toEqual([]);
        expect(over("want-3")).toBe(true);
        expect(store.browsingScopeEnded("did:key:zOther", "want-3")).toBe(
          false,
        );
      } finally {
        store.close();
      }
    });

    it("leaves a job that holds an ended scope's record adding to it no more, and starts a later job afresh", () => {
      const store = openStore();
      try {
        store.enqueue(
          "cfs:weaver",
          "ask",
          "first",
          wantJob("want-1", "want-1"),
        );
        const held = store.openBrowsingScope(PERSON, "want-1");
        held.opened(shop);

        store.wantChanged(change("want-1", false, null));
        held.opened({ name: "site-2", site: "https://bank.example" });
        const during = store.openBrowsingScope(PERSON, "want-1");
        held[Symbol.dispose]();
        during.opened(shop);
        during[Symbol.dispose]();
        using after = store.openBrowsingScope(PERSON, "want-1");

        expect(held.sessions()).toHaveLength(2);
        expect(after.sessions()).toEqual([shop]);
      } finally {
        store.close();
      }
    });
  });

  describe("reading", () => {
    it("returns `undefined` for a job it does not hold", () => {
      expect(openStore().get("job-404")).toBeUndefined();
    });

    it("lists the newest jobs first, at most `limit`", () => {
      const store = openStore();
      for (const key of ["a", "b", "c"]) {
        store.enqueue("cfs:weaver", "ask", key, request());
      }

      expect(store.list(2).map((job) => job.idempotencyKey)).toEqual([
        "c",
        "b",
      ]);
    });

    it("returns the events after a `seq`", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.claimNext();

      expect(store.events("job-1", 1).map((event) => event.body)).toEqual([
        { state: "running" },
      ]);
    });
  });

  describe("conversation()", () => {
    it("returns the first and current jobs from either end of a conversation", () => {
      const store = openStore();
      try {
        store.enqueue("cfs:weaver", "ask", "initial", request());
        store.claimNext();
        const accepted = store.acceptMessage("job-1", {
          caller: "cfs:weaver",
          idempotencyKey: "follow-up",
          message: "And another?",
        });
        if ("code" in accepted) throw new Error(accepted.code);
        store.finish("job-1", { state: "completed", recordedRun: true });

        for (const id of ["job-1", "job-2"]) {
          const conversation = store.conversation(id);
          expect(conversation?.root.id).toBe("job-1");
          expect(conversation?.head.id).toBe("job-2");
        }
      } finally {
        store.close();
      }
    });

    it("returns `undefined` for a job it does not hold", () => {
      const store = openStore();
      try {
        expect(store.conversation("job-404")).toBeUndefined();
      } finally {
        store.close();
      }
    });

    it("throws for a conversation whose predecessor job is missing", async () => {
      // Foreign keys keep a predecessor in place, so only a file written
      // without them holds such a conversation.
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-orphan-" });
      const path = join(dir, "jobs.sqlite");
      try {
        const writer = LocalJobStore.open(path);
        let id: string;
        try {
          id = added(writer.enqueue("c", "ask", "k", request())).job.id;
        } finally {
          writer.close();
        }
        const db = new Database(path);
        try {
          db.exec("PRAGMA foreign_keys = OFF");
          db.prepare("UPDATE jobs SET continues = ? WHERE id = ?").run(
            "job-gone",
            id,
          );
        } finally {
          db.close();
        }
        const store = LocalJobStore.open(path);
        try {
          expect(() => store.conversation(id)).toThrow(
            "Cannot find the conversation's predecessor job.",
          );
        } finally {
          store.close();
        }
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });

  describe("claimNext()", () => {
    it("starts the oldest queued job, and returns `undefined` with none left", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.enqueue("cfs:weaver", "ask", "b", request());

      expect(store.claimNext()?.idempotencyKey).toBe("a");
      expect(store.claimNext()).toMatchObject({
        idempotencyKey: "b",
        state: "running",
        startedAt: expect.any(String),
      });
      expect(store.claimNext()).toBeUndefined();
    });
  });

  describe("report()", () => {
    it("appends a running job's steps and commands to its view", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.claimNext();

      store.report("job-1", "step", { turn: 1, tool: "list_commands" });
      store.report("job-1", "command", { command: "loom.compose", ok: true });
      store.report("job-1", "step", { turn: 2, tool: "submit_result" });

      expect(store.get("job-1")).toMatchObject({
        seq: 5,
        step: { turn: 2, tool: "submit_result" },
        commands: [{ command: "loom.compose", ok: true }],
      });
    });

    it("appends nothing for a job that is not running", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());

      expect(store.report("job-1", "step", { tool: "x" })).toBeUndefined();
      expect(store.report("job-404", "step", { tool: "x" })).toBeUndefined();
      expect(store.get("job-1")?.seq).toBe(1);
    });
  });

  describe("requestCancel()", () => {
    it("ends a queued job `cancelled` at once", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());

      expect(store.requestCancel("job-1")).toMatchObject({
        state: "cancelled",
        cancelRequestedAt: expect.any(String),
        finishedAt: expect.any(String),
      });
      expect(store.claimNext()).toBeUndefined();
    });

    it("marks a running job, once, and leaves it to end when its run stops", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.claimNext();

      const marked = store.requestCancel("job-1");
      store.requestCancel("job-1");

      expect(marked?.state).toBe("running");
      expect(marked?.cancelRequestedAt).toBeDefined();
      expect(store.events("job-1", 2).map((event) => event.kind)).toEqual([
        "cancel",
      ]);
    });

    it("leaves an ended job as it is, and returns `undefined` for an unknown one", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.claimNext();
      store.finish("job-1", { state: "completed", result: { answer: "x" } });

      expect(store.requestCancel("job-1")?.state).toBe("completed");
      expect(store.requestCancel("job-404")).toBeUndefined();
    });
  });

  describe("finish()", () => {
    /** Helper for tests, which enqueues and claims one job. */
    const running = () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.claimNext();
      return store;
    };

    it("ends a running job `completed` with its result and report", () => {
      const store = running();

      const job = store.finish("job-1", {
        state: "completed",
        result: { answer: "Titan" },
        errorCode: "IGNORED",
        errorDetail: "IGNORED",
        report: { modelTurns: 2 },
      });

      expect(job).toMatchObject({
        state: "completed",
        result: { answer: "Titan" },
        report: { modelTurns: 2 },
        finishedAt: expect.any(String),
      });
      expect(job?.errorCode).toBeUndefined();
      expect(job?.errorDetail).toBeUndefined();
      expect(store.events("job-1", 2).map((event) => event.body)).toEqual([
        { state: "completed" },
      ]);
    });

    it("ends a running job `failed` with its error code", () => {
      const store = running();

      const job = store.finish("job-1", {
        state: "failed",
        errorCode: "LIMIT_REACHED",
      });

      expect(job).toMatchObject({
        state: "failed",
        errorCode: "LIMIT_REACHED",
      });
      expect(job?.result).toBeUndefined();
      expect(store.events("job-1", 2)[0].body).toEqual({
        state: "failed",
        errorCode: "LIMIT_REACHED",
      });
    });

    it("ends a running job `failed` with the detail of its error, in its view and its last event", () => {
      const store = running();

      const job = store.finish("job-1", {
        state: "failed",
        errorCode: "INVALID_RESULT",
        errorDetail: "no structured result was submitted",
      });

      expect(job).toMatchObject({
        state: "failed",
        errorCode: "INVALID_RESULT",
        errorDetail: "no structured result was submitted",
      });
      expect(store.events("job-1", 2)[0].body).toEqual({
        state: "failed",
        errorCode: "INVALID_RESULT",
        errorDetail: "no structured result was submitted",
      });
    });

    it("ends a job asked to stop `cancelled`, whatever its run reported", () => {
      const store = running();
      store.requestCancel("job-1");

      const job = store.finish("job-1", {
        state: "failed",
        errorCode: "PROVIDER_FAILURE",
        errorDetail: "the model failed",
      });

      expect(job?.state).toBe("cancelled");
      expect(job?.errorCode).toBeUndefined();
      expect(job?.errorDetail).toBeUndefined();
    });

    it("stores a completed job's missing result as `null`, and a failure without a code as none", () => {
      const store = running();
      expect(store.finish("job-1", { state: "completed" })?.result).toBeNull();

      const other = openStore();
      other.enqueue("cfs:weaver", "ask", "a", request());
      other.claimNext();
      expect(other.finish("job-1", { state: "failed" })?.errorCode)
        .toBeUndefined();
    });

    it("returns `undefined` for a job that is not running", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());

      expect(store.finish("job-1", { state: "completed" })).toBeUndefined();
      expect(store.get("job-1")?.state).toBe("queued");
    });
  });

  describe("recover()", () => {
    it("ends every running job `interrupted` and leaves queued ones to start", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "a", request());
      store.enqueue("cfs:weaver", "ask", "b", request());
      store.claimNext();

      expect(store.recover()).toEqual(["job-1"]);
      expect(store.get("job-1")).toMatchObject({
        state: "interrupted",
        errorCode: RUNNER_RESTARTED,
      });
      expect(store.get("job-2")?.state).toBe("queued");
      expect(store.recover()).toEqual([]);
    });

    it("holds the queued jobs that read the person's consent until a command host that sends wants has sent what it owed, and no other", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "consent", {
        ...request(),
        ...SESSIONS,
        context: { person: PERSON },
      });
      store.enqueue("cfs:weaver", "ask", "plain", request());

      store.recover(new Set(), true);
      store.enqueue("cfs:weaver", "ask", "later", {
        ...request(),
        ...SESSIONS,
        context: { person: PERSON },
      });
      const before = [store.claimNext()?.id, store.claimNext()?.id];
      const none = store.claimNext();
      const delivered = [store.wantsDelivered(), store.wantsDelivered()];

      expect(before).toEqual(["job-2", "job-3"]);
      expect(none).toBeUndefined();
      expect(delivered).toEqual([true, false]);
      expect(store.claimNext()?.id).toBe("job-1");
    });

    it("holds the follow-up it opens for a job it ends", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "consent", {
        ...request(),
        ...SESSIONS,
        context: { directCommand: { person: PERSON } },
      });
      store.claimNext();
      store.acceptMessage("job-1", {
        caller: "cfs:weaver",
        idempotencyKey: "then",
        message: "And the red ones?",
        directCommand: { person: PERSON },
      });

      store.recover(new Set(["job-1"]), true);
      const followUp = store.get("job-1")?.continuedBy;
      const held = store.claimNext();
      store.wantsDelivered();

      expect(followUp).toBeDefined();
      expect(held).toBeUndefined();
      expect(store.claimNext()?.id).toBe(followUp);
    });

    it("holds nothing when the command host does not say it sends wants", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "consent", {
        ...request(),
        ...SESSIONS,
        context: { person: PERSON },
      });

      store.recover();

      expect(store.claimNext()?.id).toBe("job-1");
    });

    it("holds nothing when the command host said so before it ran", () => {
      const store = openStore();
      store.enqueue("cfs:weaver", "ask", "consent", {
        ...request(),
        ...SESSIONS,
        context: { person: PERSON },
      });

      const delivered = store.wantsDelivered();
      store.recover(new Set(), true);

      expect(delivered).toBe(false);
      expect(store.claimNext()?.id).toBe("job-1");
    });
  });

  describe("subscribe()", () => {
    it("tells a listener of each committed event until it stops", () => {
      const store = openStore();
      const seen: [string, LocalJobEvent][] = [];
      const stop = store.subscribe((id, event) => seen.push([id, event]));

      store.enqueue("cfs:weaver", "ask", "a", request());
      store.claimNext();
      store.recover();
      stop();
      store.enqueue("cfs:weaver", "ask", "b", request());

      expect(seen.map(([id, event]) => [id, event.seq, event.body.state]))
        .toEqual([
          ["job-1", 1, "queued"],
          ["job-1", 2, "running"],
          ["job-1", 3, "interrupted"],
        ]);
    });
  });

  describe("open()", () => {
    it("recovers an acknowledged job after the writer is killed and preserves its idempotency key", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-killed-" });
      const path = join(dir, "jobs.sqlite");
      const module = new URL("../../src/local-jobs/store.ts", import.meta.url);
      try {
        const child = await runDenoCommandWithTemporaryLock({
          root: fromFileUrl(new URL("../../../../", import.meta.url)),
          args: () => [
            "eval",
            "--no-lock",
            `
            import { LocalJobStore } from ${JSON.stringify(module.href)};
            const store = LocalJobStore.open(${JSON.stringify(path)});
            const result = store.enqueue("caller", "read", "key", ${
              JSON.stringify(request())
            });
            await Deno.stdout.write(new TextEncoder().encode(JSON.stringify(result)));
            Deno.kill(Deno.pid, "SIGKILL");
          `,
          ],
        });
        expect(child.signal).toBe("SIGKILL");
        const acknowledged = JSON.parse(new TextDecoder().decode(child.stdout));
        expect(acknowledged.created).toBe(true);
        const reopened = LocalJobStore.open(path);
        try {
          expect(reopened.get(acknowledged.job.id)).toMatchObject({
            state: "queued",
            request: request(),
            seq: 1,
          });
          expect(added(reopened.enqueue("caller", "read", "key", request())))
            .toMatchObject({
              created: false,
              job: { id: acknowledged.job.id },
            });
          expect(reopened.enqueue("caller", "read", "key", request("other")))
            .toHaveProperty("conflict");
          expect(reopened.list(10)).toHaveLength(1);
        } finally {
          reopened.close();
        }
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("uses full synchronous WAL commits for acknowledged jobs", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-durable-" });
      const exec = spy(Database.prototype, "exec");
      let store: LocalJobStore | undefined;
      try {
        store = LocalJobStore.open(join(dir, "jobs.sqlite"));
        const database = exec.calls[0].self;
        expect(database?.prepare("PRAGMA journal_mode").get()).toEqual({
          journal_mode: "wal",
        });
        expect(database?.prepare("PRAGMA synchronous").get()).toEqual({
          synchronous: 2,
        });
      } finally {
        exec.restore();
        store?.close();
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("keeps refused command details in events and the job snapshot across a reopen", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-errors-" });
      try {
        const path = join(dir, "jobs.sqlite");
        const first = LocalJobStore.open(path);
        const { job } = added(
          first.enqueue("cfs:weaver", "ask", "a", request()),
        );
        first.claimNext();
        const command = {
          command: "loom.compose",
          ok: false,
          code: "bad-args",
          hostCode: "refused",
          error: "components must contain between 1 and 100 references",
        };
        first.report(job.id, "command", command);
        first.close();

        const second = LocalJobStore.open(path);
        try {
          expect(second.get(job.id)?.commands).toEqual([command]);
          expect(second.events(job.id, 2)[0].body).toEqual(command);
        } finally {
          second.close();
        }
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("keeps jobs across a reopen of the same file", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-store-" });
      try {
        const path = join(dir, "jobs.sqlite");
        const first = LocalJobStore.open(path);
        first.enqueue("cfs:weaver", "ask", "a", request());
        first.close();

        const second = LocalJobStore.open(path);
        expect(second.list(10).map((job) => job.idempotencyKey)).toEqual([
          "a",
        ]);
        expect(second.list(10)[0].id).toMatch(/^job-/);
        second.close();
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("throws for a file that is not a database", async () => {
      const dir = await Deno.makeTempDir({ prefix: "local-jobs-store-" });
      try {
        const path = join(dir, "jobs.sqlite");
        await Deno.writeTextFile(path, "not a database ".repeat(100));

        expect(() => LocalJobStore.open(path)).toThrow();
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});
