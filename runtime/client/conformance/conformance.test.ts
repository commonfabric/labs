import { expect } from "@std/expect";
import { join } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { describe, it } from "@commonfabric/test-support/test";

import { RowDriver } from "../src/driver/mod.ts";
import { SigningKey } from "../src/identity/mod.ts";
import {
  decodeClientMessage,
  decodeRows,
  FrameReader,
} from "../src/protocol/mod.ts";
import {
  addArguments,
  check,
  columns,
  committed,
  integers,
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
        async read(count) {
          expect(driver.root.instanceId).toBe(instance);
          const first = await driver.subscribe(++subId, undefined, {
            window: { count, cursor: new Uint8Array() },
          });
          if (first.kind !== "first") throw new Error("Expected baseline");
          const rows = decodeRows(first, subId, description);
          driver.unsubscribe(subId);
          return {
            generation: first.positions.generation,
            fields: columns(rows),
            values: integers(rows),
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
        const bin = Deno.env.get("CF_TEST_BIN_DIR");
        const result = await new Deno.Command(bin ? join(bin, "cf") : "cargo", {
          cwd: new URL("../../core/", import.meta.url),
          args: [
            ...bin ? [] : ["run", "--locked", "--quiet", "--bin", "cf", "--"],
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
        async read(count) {
          const result = await cli(
            "read",
            address,
            "--count",
            String(count),
            "--projection",
            "0",
          );
          if (
            result.status !== "first" ||
            typeof result.generation !== "number" ||
            typeof result.sub_id !== "number" ||
            typeof result.identifiers !== "string" ||
            typeof result.projection !== "string" ||
            typeof result.labels !== "string"
          ) {
            throw new Error("Missing CLI baseline");
          }
          expect(result).not.toHaveProperty("position");
          expect(result).not.toHaveProperty("user_position");
          const generation = BigInt(result.generation);
          // The CLI exposes the dictionaries and projection of its one subscription.
          const rows = decodeRows(
            {
              kind: "first",
              seq: 1n,
              requestId: result.sub_id,
              subId: result.sub_id,
              positions: {
                space: BigInt(Number.MAX_SAFE_INTEGER),
                generation,
              },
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
          return {
            generation,
            fields: columns(rows),
            values: integers(rows),
            hasMore: rows.hasMore,
          };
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
            const entry = new FrameReader(
              await Deno.readFile(join(dir, "journal", id + ".entry")),
              "payload",
            );
            expect(entry.bytes(4)).toEqual(
              new TextEncoder().encode("CFJR"),
            );
            const event = decodeClientMessage(entry.blob());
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

/** Gives the CLI and the TypeScript driver the same test principal. */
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
      messages: 123,
      addresses: 156,
      delegations: 82,
      identity: 12,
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
