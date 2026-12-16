import { expect } from "@std/expect";
import { join } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { describe, it } from "@commonfabric/test-support/test";

import {
  connectRowAdapter,
  deriveToolCallEventId,
} from "../../cf-harness/src/row-adapter/mod.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { didFromDigest, SigningKey } from "../src/identity/mod.ts";
import { decodeClientMessage, decodeRows } from "../src/protocol/mod.ts";
import {
  addArguments,
  check,
  columns,
  committed,
  requireLiveRoster,
  runMatrix,
  type Surface,
  target,
  vectorChecks,
  withDeployment,
} from "./mod.ts";

const surfaces: Surface[] = [
  {
    name: "RowDriver",
    mode: "live",
    projection: [0, 1],
    async open(d, instance, description) {
      const driver = await RowDriver.connect(d.origin, d.key, d.identity);
      let subId = 0;
      return {
        close: () => driver.close(),
        async read() {
          expect(driver.root.instanceId).toBe(instance);
          const first = await driver.subscribe(++subId, undefined, {
            window: { count: 1, cursor: new Uint8Array() },
          });
          if (first.kind !== "first") throw new Error("Expected baseline");
          const rows = decodeRows(first, subId, description);
          driver.unsubscribe(subId);
          return {
            positions: first.positions,
            fields: columns(rows),
            hasMore: rows.hasMore,
          };
        },
        async add(id, createdAtMs, value) {
          const event = {
            ...driver.event(0, addArguments(value), id),
            createdAtMs,
          };
          const result = committed(event, await driver.invoke(event));
          expect(await driver.queryOutcome(event)).toEqual({
            kind: "found",
            outcome: result,
          });
          return { eventId: id, reference: result.minted[0].id };
        },
      };
    },
  },
  {
    name: "cf-harness",
    mode: "once",
    projection: [0],
    async open(d, instance, description) {
      const client = await connectRowAdapter(
        d.origin,
        {
          key: d.key,
          directory: {
            space: didFromDigest(Uint8Array.fromHex(d.space)),
            entity: "cfrow1:" + instance,
          },
        },
        d.identity,
        { ceiling: [], label: () => ({}) },
      );
      return {
        close: () => client.close(),
        async read() {
          expect(client.principal).toBe(d.key.did);
          const catalog = client.discover();
          expect(catalog.planHash).toBe(description.planHash);
          expect(catalog.verbs.map((v) => v.name)).toContain("add");
          const { positions, value } = await client.readTool(
            catalog.views[0],
            {},
            {
              window: { count: 1, cursor: new Uint8Array() },
              projection: [0],
            },
          );
          const fields = value.edits.flatMap((e) =>
            e.kind === "update" ? [Object.keys(e.fields).map(Number)] : []
          );
          return { positions, fields, hasMore: value.hasMore };
        },
        async add(id, createdAtMs, value) {
          const outcome = await client.callTool(
            "add",
            { "0": value },
            id,
            0,
            createdAtMs,
          );
          if (
            outcome.status !== "committed" || typeof outcome.value !== "string"
          ) throw new Error("Expected committed handle");
          expect(outcome.handles).toEqual([outcome.value]);
          return {
            eventId: deriveToolCallEventId(id, 0).toHex(),
            reference: outcome.value,
          };
        },
      };
    },
  },
];

/** Runs the shipped CLI with a private journal for this fixture only. */
function commandLine(dir: string, key: string): Surface {
  return {
    name: "cf",
    mode: "once",
    projection: [0],
    async open(d, instance, description) {
      const canonical = target(d.origin, d.space, instance);
      const server = "ws://" + new URL(d.origin).host;

      /** Invokes the checkout's pinned binary and requires a JSON response. */
      async function cli(...args: string[]) {
        const result = await new Deno.Command("cargo", {
          cwd: new URL("../../core/", import.meta.url),
          args: [
            "run",
            "--locked",
            "--quiet",
            "--bin",
            "cf",
            "--",
            "--server",
            server,
            "--key",
            key,
            "--deployment",
            d.identity,
            "--journal-dir",
            join(dir, "journal"),
            ...args,
          ],
        }).output();
        const output = new TextDecoder().decode(result.stdout);
        if (!result.success) {
          throw new Error(
            args[0] + " failed " + output +
              new TextDecoder().decode(result.stderr),
          );
        }
        const reply: unknown = JSON.parse(output);
        if (!isObjectNotArray(reply)) {
          throw new Error("Expected a command result");
        }
        return reply;
      }

      const current = await cli(
        "describe",
        canonical.replace("cf:", "CF:") + "/",
      );
      expect(current.address).toBe(canonical);
      expect(current.plan_hash).toBe(description.planHash);
      const view = description.exports.find((e) => e.kind !== "verb");
      if (!view) throw new Error("Missing fixture view");
      const address = canonical + "/" + encodeURIComponent(view.name);
      const replay = await RowDriver.connectDirectory(
        d.origin,
        d.key,
        d.identity,
        d.space,
      );
      let previous: string | undefined;
      return {
        close: () => replay.close(),
        async read() {
          const result = await cli(
            "read",
            address,
            "--count",
            "1",
            "--projection",
            "0",
          );
          if (
            result.status !== "first" || typeof result.position !== "number" ||
            typeof result.generation !== "number" ||
            typeof result.sub_id !== "number" ||
            typeof result.identifiers !== "string" ||
            typeof result.projection !== "string" ||
            typeof result.labels !== "string"
          ) {
            throw new Error("Missing CLI baseline");
          }
          expect(result.user_position).toBeNull();
          const positions = {
            space: BigInt(result.position),
            generation: BigInt(result.generation),
          };
          // The CLI exposes the dictionaries and projection of its one subscription.
          const rows = decodeRows(
            {
              kind: "first",
              seq: 1n,
              requestId: result.sub_id,
              subId: result.sub_id,
              positions,
              identifiers: Uint8Array.fromHex(result.identifiers),
              labels: Uint8Array.fromHex(result.labels),
              rows: Uint8Array.fromHex(result.projection),
              plans: new Uint8Array(),
              supportRows: new Uint8Array(),
            },
            result.sub_id,
            description,
          );
          expect(rows.instance).toBe(instance);
          return { positions, fields: columns(rows), hasMore: rows.hasMore };
        },
        async add(id, _createdAtMs, value) {
          if (previous === id) {
            // The server requires the root to be resolved on the sending
            // session. Redeliver the CLI's journaled event on that session.
            const found = await cli("outcome", id);
            expect(found.status).toBe("committed");
            const resolved = await replay.resolve(canonical);
            expect(resolved.kind).toBe("found");
            expect((await replay.describe(instance)).planHash).toBe(
              description.planHash,
            );
            const entry: unknown = JSON.parse(
              await Deno.readTextFile(join(dir, "journal", id + ".json")),
            );
            if (!isObjectNotArray(entry) || typeof entry.request !== "string") {
              throw new Error("Missing journaled request");
            }
            const event = decodeClientMessage(
              Uint8Array.fromHex(entry.request),
            );
            if (event.kind !== "event") {
              throw new Error("Expected a verb event");
            }
            expect(event.clientEventId).toBe(id);
            expect(event.arguments).toEqual(addArguments(value));
            const receipt = committed(event, await replay.invoke(event));
            const reference = target(d.origin, d.space, receipt.minted[0].id);
            expect(found.result).toBe(reference);
            return { eventId: id, reference };
          }
          const reply = await cli(
            "call",
            canonical + "/add",
            JSON.stringify({ "0": value }),
            "--event-id",
            id,
          );
          previous = id;
          expect(reply.client_event_id).toBe(id);
          expect(reply.status).toBe("committed");
          if (typeof reply.result !== "string") {
            throw new Error("Missing created reference");
          }
          expect(reply.minted).toEqual([reply.result]);
          return { eventId: id, reference: reply.result };
        },
      };
    },
  };
}

/** Gives the native client and both TypeScript adapters the same test principal. */
export async function runLive() {
  const dir = await Deno.makeTempDir({ prefix: "row-cli-" });
  try {
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const key = join(dir, "writer.key");
    await Deno.writeFile(key, seed, { mode: 0o600 });
    return await withDeployment(
      (d) => runMatrix(d, [...surfaces, commandLine(dir, key)]),
      new SigningKey(seed),
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

describe("conformance", () => {
  it("verifies every shared vector and both row deliveries", () => {
    expect(
      Object.fromEntries(
        Object.entries(vectorChecks).map(([k, f]) => [k, f()]),
      ),
    ).toEqual({
      messages: 120,
      addresses: 156,
      delegations: 80,
      identity: 20,
    });
  });
  it("reports a failed contract with its diagnostic", async () => {
    expect(
      await check("read", () => {
        throw new Error("Projection mismatch");
      }),
    ).toEqual({
      row: "read",
      status: "fail",
      detail: "Projection mismatch",
    });
  });
  const ignore =
    Deno.permissions.querySync({ name: "net" }).state !== "granted";
  it("reports every live contract and surface against the signed server", {
    ignore,
  }, async () => {
    const rows = await runLive();
    expect(rows.filter((r) => r.status === "fail")).toEqual([]);
    expect(rows.filter((r) => r.status === "pass").map((r) => r.row)).toEqual([
      "connect",
      "resolve",
      "describe",
      "read",
      "follow",
      "call",
      "outcome-recovery",
      "restart-and-generation",
      "surface-adapters",
      "surface/RowDriver",
      "surface/cf-harness",
      "surface/cf",
      "create",
      "invite-and-redeem",
      "delegation",
    ]);
    for (const missing of rows) {
      const incomplete = rows.filter((r) => r !== missing);
      expect(() => requireLiveRoster(incomplete)).toThrow("Incomplete live");
      expect(() => requireLiveRoster([...incomplete, incomplete[0]])).toThrow(
        "Incomplete live",
      );
    }
    const contracts = rows.filter((r) => !r.row.startsWith("surface/"));
    const count = (status: string) =>
      contracts.filter((r) => r.status === status).length;
    expect({
      passed: count("pass"),
      failed: count("fail"),
      pending: count("pending"),
    })
      .toEqual({ passed: 12, failed: 0, pending: 0 });
  });
});
