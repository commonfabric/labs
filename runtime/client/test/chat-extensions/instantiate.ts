/** Invokes the signed directory creation verb in Deno and Chrome. */

import type { RowDriver } from "../../src/driver/mod.ts";
import {
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "../../src/protocol/mod.ts";

/** Returns only a confirmed instance ID or an explicit admission failure. */
export async function instantiatePlan(
  driver: RowDriver,
  lineage: string,
  fields: Map<number, ResultValue>,
  root: boolean,
) {
  const args = spaceArguments(
    new Map<number, ResultValue>([
      [1, { kind: "bytes", value: Uint8Array.fromHex(lineage) }],
      [2, { kind: "record", fields }],
      [3, { kind: "bool", value: root }],
    ]),
  );
  const result = await driver.call(spaceVerbs.instantiate, args, {
    instance: await driver.spaceInstance(),
  });
  if (result.kind === "rejected" || result.kind === "refused") {
    return { status: result.kind, reason: result.reason.class };
  }
  if (
    result.kind !== "committed" || result.result.kind !== "value" ||
    result.result.value.kind !== "bytes"
  ) throw new Error("Unexpected creation receipt " + result.kind);
  return { status: result.kind, instance: result.result.value.value.toHex() };
}
