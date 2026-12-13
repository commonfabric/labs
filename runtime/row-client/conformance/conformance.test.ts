import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  connectRowAdapter,
  deriveToolCallEventId,
} from "../../cf-harness/src/row-adapter/mod.ts";
import { rowAddress } from "../../cli/lib/row/address.ts";
import { openCliRowSession } from "../../cli/lib/row/client.ts";
import {
  argumentsFor,
  describeInstance,
  read,
} from "../../cli/lib/row/operations.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { didFromDigest } from "../src/identity/mod.ts";
import {
  decodeRows,
  encodeMessage,
  type EventMessage,
} from "../src/protocol/mod.ts";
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

/** Test adapters for the three public APIs that consume the row protocol. */
export const surfaces: Surface[] = [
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
  {
    name: "cf",
    mode: "once",
    projection: [0],
    async open(d, instance, description) {
      const canonical = target(d.origin, d.space, instance);
      const address = rowAddress(canonical.replace("cf:", "CF:") + "/");
      const session = await openCliRowSession(d.origin, d.key, d.identity);
      return {
        close: session.close,
        async read() {
          expect(session.principal).toBe(d.key.did);
          const result = await read(session, address, {}, 1, "0");
          const fields = result.rows.map((row) =>
            row.fields instanceof Map ? [...row.fields.keys()].map(Number) : []
          );
          return {
            positions: result.positions,
            fields,
            hasMore: result.hasMore,
          };
        },
        async add(clientEventId, createdAtMs, value) {
          const current = await describeInstance(session, address);
          expect(current.address).toBe(canonical);
          expect(current.description.planHash).toBe(description.planHash);
          const verb = current.description.exports.find((e) =>
            e.name === "add"
          );
          if (verb?.kind !== "verb") throw new Error("Missing add verb");
          const event: EventMessage = {
            kind: "event",
            space: d.space,
            instance,
            planHash: current.description.planHash,
            handler: verb.id,
            clientEventId,
            createdAtMs,
            arguments: argumentsFor(verb, { "0": value }, address).bytes,
            sessionValues: new Uint8Array(),
            dependencies: [],
          };
          const reply = await session.invoke(
            encodeMessage(event),
            clientEventId,
          );
          return {
            eventId: clientEventId,
            reference: committed(event, reply).minted[0].id,
          };
        },
      };
    },
  },
];

describe("conformance", () => {
  it("verifies every shared vector and both row deliveries", () => {
    expect(
      Object.fromEntries(
        Object.entries(vectorChecks).map(([k, f]) => [k, f()]),
      ),
    ).toEqual({
      messages: 114,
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
    const rows = await withDeployment((d) => runMatrix(d, surfaces));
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
