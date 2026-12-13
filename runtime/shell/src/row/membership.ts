/** Maps authenticated space-instance reads to membership protocol steps. */

import { type RowDriver, spaceDigest } from "@commonfabric/lib-shell/row";
import type { Column, RowDelivery } from "@commonfabric/row-client/protocol";

import { personalDirectory } from "./directory.ts";
import type { MembershipTarget } from "./leave.ts";

/** Reads the one row of a reserved singleton, rejecting incomplete responses. */
export function singleton(rows: RowDelivery) {
  const updates = rows.edits.filter((e) => e.kind === "update");
  const placed = rows.edits.filter((e) => e.kind === "place");
  if (
    rows.hasMore || updates.length !== 1 || placed.length !== 1 ||
    updates[0].id !== placed[0].id
  ) throw new Error("Incomplete singleton");
  return updates[0].fields;
}

/** A role inherited from everyone can remain after the caller has left. */
export function ownEntry(fields: ReadonlyMap<number, Column | undefined>) {
  const role = fields.get(1)?.value;
  const own = fields.get(2)?.value;
  const entry = fields.get(3)?.value;
  if (role?.kind !== "enum" || own?.kind !== "bool" || role.value > 3) {
    throw new Error("Invalid membership");
  }
  if (!own.value && !entry) return;
  if (entry?.kind !== "bytes" || entry.value.length !== 16) {
    throw new Error("Server did not supply the membership identifier");
  }
  return {
    membershipId: entry.value.toHex(),
    role: ["sender", "reader", "writer", "owner"][role.value],
  };
}

/** Resolves afresh so an unavailable deployment never looks like a leave. */
export function membershipTarget(
  driver: RowDriver,
  principal: string,
  authority: string,
  did: string,
  instance: string,
): MembershipTarget {
  const space = spaceDigest(did);
  return {
    principal,
    did,
    instance,
    async me() {
      const result = await driver.resolve(`cf://${authority}/${did}/~space`);
      if (result.kind === "notFound") return;
      if (
        result.kind !== "found" || result.target.kind !== "instance" ||
        result.space !== space || result.entity !== instance
      ) {
        throw new Error("Target instance unconfirmed");
      }
      return ownEntry(singleton(await driver.read(1, { instance })));
    },
    send(handler, args, id) {
      return driver.invoke(driver.event(handler, args, id, { instance }));
    },
  };
}

/** Uses the installed interface for the root's views and verb identifiers. */
export async function openDirectory(
  driver: RowDriver,
  principal: string,
  instance: string,
) {
  const description = await driver.describe(instance);
  return personalDirectory({
    principal,
    description,
    read: (view, field) =>
      driver.read(view, { instance, projection: [field] }, description),
    invoke(name, args, eventId) {
      const verb = description.exports.find((e) =>
        e.kind === "verb" && e.name === name
      );
      if (!verb) throw new Error("Missing directory verb " + name);
      return driver.invoke(
        driver.event(verb.id, args, eventId, {
          instance,
          planHash: description.planHash,
        }),
      );
    },
  });
}
