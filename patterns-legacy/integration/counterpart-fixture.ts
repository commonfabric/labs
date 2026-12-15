/**
 * Someone for an integration test to start a FabriChat direct chat with: a
 * person with a profile of their own, in a space of its own that grants anyone
 * `WRITE`, as a person's profile has, so the one starting the chat can read
 * whose it is.
 */

import { debugStr, type FabricValue } from "@commonfabric/data-model";
import { type DID, Identity } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import type { Server } from "@commonfabric/memory/v2/server";
import { type NormalizedFullLink, Runtime } from "@commonfabric/runner";
import { EmulatedStorageManager } from "@commonfabric/runner/storage/cache.deno";

import type {
  MultiRuntimeCfcOptions,
  MultiRuntimeHarness,
  MultiRuntimeSession,
} from "./multi-runtime-harness.ts";
import { writeOwnProfile } from "./own-profile-fixture.ts";

/** The access list of a profile's space, beside its owner's own entry. */
export const PROFILE_SPACE_GRANTS: ACL = { "*": "WRITE" };

/**
 * Writes a profile named `name` as `person`, from a runtime of their own on
 * `server`, which is disposed once the profile is stored, and returns the link
 * to it.
 */
export async function writeCounterpartProfile(
  server: Server,
  person: Identity,
  name: string,
): Promise<NormalizedFullLink> {
  const storageManager = EmulatedStorageManager.connectTo(server, {
    as: person,
  });
  const runtime = new Runtime({
    apiUrl: new URL(import.meta.url),
    storageManager,
  });
  try {
    const profile = await writeOwnProfile(
      runtime,
      await runtime.createSpace({ grants: PROFILE_SPACE_GRANTS }),
      "own profile",
      name,
    );
    await runtime.idle();
    await storageManager.synced();
    return profile.getAsNormalizedFullLink();
  } finally {
    await runtime.dispose();
    await storageManager.close();
  }
}

/** A person a session of a harness starts a direct chat with. */
export interface HarnessCounterpart {
  /** The person's principal. */
  did: DID;

  /** Their own profile, as an event carries a link to it. */
  profile: FabricValue;
}

/**
 * Adds a person labeled `label` to `harness` for long enough to write a
 * profile of their own, and returns them. The harness's space admits them only
 * meanwhile, by a grant `host`, an OWNER of it, makes and takes back, so its
 * access list is then what it was, whether or not the profile was written.
 * `cfc` is the settings their session runs under, which a harness whose
 * sessions name theirs needs.
 *
 * @throws The error of the one step that fails, or an `AggregateError` holding
 *   each failure, the earliest first, when undoing a step fails as well.
 */
export async function addCounterpart(
  harness: MultiRuntimeHarness,
  host: MultiRuntimeSession,
  label: string,
  cfc?: Omit<MultiRuntimeCfcOptions, "cfcReadMaxConfidentiality">,
): Promise<HarnessCounterpart> {
  const identity = await Identity.fromPassphrase(
    `multi-runtime-harness ${label}`,
    { implementation: "noble" },
  );
  const did = identity.did();
  await host.grantOwner(harness.spaceDid, did);
  // What undoes each step taken, the latest first.
  const undo = [() => host.removeFromAccessList(harness.spaceDid, did)];
  const failures: unknown[] = [];
  let profile: FabricValue;
  try {
    const session = await harness.addSession({
      label,
      identity,
      ...(cfc === undefined ? {} : { cfc }),
    });
    undo.unshift(() => harness.closeSession(label));
    profile = await session.createOwnProfile(label, PROFILE_SPACE_GRANTS);
    await harness.settle();
  } catch (error) {
    failures.push(error);
  }
  for (const step of undo) {
    try {
      await step();
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length === 1) throw failures[0];
  if (failures.length > 1) {
    throw new AggregateError(
      failures,
      debugStr`Adding ${label}, and then undoing it, failed`,
    );
  }
  await harness.settle();
  return { did, profile };
}
