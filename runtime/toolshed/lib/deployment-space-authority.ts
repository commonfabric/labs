/**
 * What this toolshed's checks of a caller against a space's ACL read: its
 * runtime, its identity, its configuration, and the ACL documents its own
 * memory server holds.
 */

import { aclDocId } from "@commonfabric/memory/acl";
import env from "@/env.ts";
import { runtime } from "@/index.ts";
import { identity } from "@/lib/identity.ts";
import {
  hostsSpaceInStore,
  type SpaceAuthorityDeps,
} from "@/lib/space-authority.ts";
import { memoryEngineStoreUrl } from "@/routes/storage/memory-store-url.ts";
import { memoryServer } from "@/routes/storage/memory.ts";

const serviceDids = env.MEMORY_SERVICE_DIDS
  .split(",")
  .map((did) => did.trim())
  .filter((did) => did.length > 0);

const hostsSpace = hostsSpaceInStore(memoryEngineStoreUrl);

/**
 * Returns the dependencies `authorizeSpaceWriter()` takes on this
 * deployment, reading each space's ACL from this process's memory server.
 */
export const deploymentSpaceAuthority = (): SpaceAuthorityDeps => ({
  runtime,
  operatorDid: identity.did(),
  serviceDids,
  hostsSpace,
  aclMode: env.MEMORY_ACL_MODE,
  readAcl: async (space) =>
    (await memoryServer.readDocument(space, aclDocId(space)))?.value,
  spaceKeyRetired: (did, askElsewhere) =>
    memoryServer.spaceKeyRetired(did, askElsewhere),
});
