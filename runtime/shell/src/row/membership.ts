/** Maps authenticated space-instance reads to membership protocol steps. */

import { parseAddressStrict } from "@commonfabric/client/address";
import type {
  Column,
  Described,
  RowDelivery,
} from "@commonfabric/client/protocol";
import {
  describeSettled,
  type DeviceConnection,
  didFromDigest,
  invokeSettled,
  resolveSettled,
  type RowDriver,
  spaceDigest,
} from "@commonfabric/lib-shell/row";

import { personalDirectory } from "./directory.ts";
import type { MembershipTarget } from "./leave.ts";

/** Connects each space under the same device and deployment. */
export type Connect = (did: string) => Promise<DeviceConnection>;

/** The empty subject in the members view and reserved verbs denotes everyone. */
export function membershipSubject(value: Uint8Array) {
  return value.length ? didFromDigest(value) : "everyone";
}

/** Rejects cross-deployment addresses before sending anything to this socket. */
export function localSpace(address: string) {
  const parsed = parseAddressStrict(address);
  if (!parsed.space || !address.startsWith("cf://" + location.host + "/")) {
    throw new Error("Open this address on its own deployment.");
  }
  return parsed.space;
}

/** Resolves the permanent instance without creating a space or a root. */
export async function directoryFor(
  connect: Connect,
  principal: string,
  did = principal,
) {
  const { driver } = await connect(did);
  const result = await resolveSettled(
    driver,
    `cf://${location.host}/${did}/~root`,
  );
  if (
    result.kind !== "found" || result.target.kind !== "instance" ||
    result.space !== spaceDigest(did)
  ) {
    throw new Error(
      result.kind === "unavailable"
        ? "Directory unavailable"
        : "Personal directory not installed",
    );
  }
  return openDirectory(driver, principal, result.entity);
}

/** Reads only the released title of the space's designated root. */
export async function rootTitle(driver: RowDriver, did: string) {
  const space = spaceDigest(did);
  const root = await driver.resolve(`cf://${location.host}/${did}/~root`);
  if (
    root.kind !== "found" || root.target.kind !== "instance" ||
    root.space !== space
  ) return;
  const api = await driver.describe(root.entity, { space });
  return await instanceTitle(driver, space, root.entity, api);
}

/** Reads the title that an instance releases to this session. */
export async function instanceTitle(
  driver: RowDriver,
  space: string,
  instance: string,
  api: Described,
) {
  // Some roots publish their name as an ordinary output. A refused or
  // empty title still takes precedence over that output.
  const title = api.exports.find((e) => e.kind === "title") ??
    api.exports.find((e) => e.kind === "output" && e.name === "name");
  if (
    !title || title.kind === "verb" || title.parameters.length ||
    title.rows.kind !== "record" ||
    title.rows.fields.length !== 1
  ) return;
  const { id: field, type } = title.rows.fields[0];
  const scalar = type.kind === "optional" ? type.element : type;
  if (scalar.kind !== "scalar" || scalar.name !== "string") return;
  const rows = await driver.read(title.id, {
    space,
    instance: title.origin?.instance ?? instance,
    projection: [field],
  }, api);
  const value = singleton(rows).get(field)?.value;
  if (value?.kind === "text") return value.value;
}

/** Reads the one row of a singleton, rejecting incomplete responses. */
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
  const description = await describeSettled(driver, instance);
  return personalDirectory({
    principal,
    description,
    list: (view) =>
      driver.list(
        view,
        { instance: view.origin?.instance ?? instance },
        description,
      ),
    invoke(name, args, eventId) {
      const verb = description.exports.find((e) =>
        e.kind === "verb" && e.name === name
      );
      if (!verb) throw new Error("Missing directory verb " + name);
      return invokeSettled(
        driver,
        driver.event(verb.id, args, eventId, {
          instance: verb.origin?.instance ?? instance,
          planHash: verb.origin?.planHash ?? description.planHash,
        }),
      );
    },
  });
}
