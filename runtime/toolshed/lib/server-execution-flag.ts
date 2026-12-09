// The toolshed process's ONE resolution of the server-execution v2 flag
// (docs/specs/server-side-execution/; docs/plans/server-execution-v2.md
// Phase 7): the environment's explicit `EXPERIMENTAL_SERVER_EXECUTION`
// value when set, else the value of the deployment this toolshed follows
// (`EXPERIMENTAL_FOLLOWED_POSTURE`), else the first-party default. Both consumers in this
// process — the serving-host bootstrap (`server-execution.ts`) and the
// memory server's service-principal grant (`routes/storage/memory.ts`) —
// read THIS, so they can never disagree about the posture. Kept a leaf
// module (no runner executor imports) so the memory route can import it
// without pulling the serving loop.

import {
  type EnvReader,
  experimentalOptionsWithFollowedPosture,
} from "@commonfabric/runner";
import { isCanonicalEd25519DID } from "@commonfabric/identity";
import { SERVER_EXECUTION_DEFAULT_ENABLED } from "@commonfabric/memory/v2/server-execution-default";

/** Whether THIS toolshed process runs the server-execution v2 posture:
 * the explicit env value if present (`"true"` / `"false"`), else the
 * followed deployment's, else `SERVER_EXECUTION_DEFAULT_ENABLED`. */
export function serverExecutionEnabledFromEnv(envGet: EnvReader): boolean {
  return experimentalOptionsWithFollowedPosture(envGet).serverExecution ??
    SERVER_EXECUTION_DEFAULT_ENABLED;
}

/**
 * The memory-server ACL principal lists for this process (OW31, RULED
 * 2026-08-18/19; protocol.md §2b's "read a foreign doc" row):
 *
 * - `serviceDids` — under the flag, the operator-configured
 *   `MEMORY_SERVICE_DIDS` list VERBATIM: the process identity is NOT
 *   added to it. (The Phase-7 posture — the process identity as an
 *   implicit-OWNER memory service principal wherever the operator had
 *   not listed it — is RETIRED by the OW31 ruling: the serving identity
 *   is not an implicit owner of users' spaces. If a future stage needs
 *   the process identity to WRITE over the session plane, the answer is
 *   a wave-stamped path or an explicit grant — never re-adding it to
 *   this list.) OFF the flag, the configured list with the process
 *   identity added: this process's `IndexedCollectionHost` reads member
 *   documents and writes collection databases in users' spaces over
 *   loopback sessions, which is the one write path into those spaces a
 *   process with no serving loop has. The entry goes with the OFF arm
 *   (docs/features/indexed-collections.md, "Which runtime maintains").
 * - `delegatingDids` — under the flag, this process's own identity; OFF
 *   the flag, empty. A delegating principal's loopback sessions may
 *   carry the session-level READ binding (`actingAs: "space-owner"`):
 *   the memory server resolves the space's ACL OWNER — the user whose
 *   space it is — and the session's READ-class capability decisions run
 *   as that user (session.open on an owner-only home space included),
 *   mirroring the write posture's delegated carriage. The service
 *   identity itself reads a space's ACL ONLY (the server dereferences
 *   it during that resolution); WRITE/OWNER requirements keep resolving
 *   against the envelope, so the binding grants no write path. The
 *   trust footing is LT5's: the co-hosted process is already trusted
 *   for carried actor claims on the write plane (the engine-direct
 *   sink), so binding its READS to the attributed user grants nothing
 *   the process does not structurally hold — it ATTRIBUTES what was
 *   ambient.
 * - `isDelegatingPeer` — under the flag, the `listsPeer` the caller gave,
 *   and otherwise absent. A deployment behind the memory router gives each
 *   toolshed an identity of its own, and a crossing into a space another
 *   toolshed owns reaches that owner as a session of the toolshed that
 *   sent it (owner routing, serving-loop.md §2). The owner admits it when
 *   the deployment's directory lists the sender as a toolshed: the
 *   directory already decides which process owns each space, so the
 *   processes it names are the co-hosted ones the LT5 footing covers. The
 *   directory is read on each decision, so the class follows it. A process
 *   with no directory has no peers to name, and its class is its own
 *   identity alone, which covers a deployment whose processes share one.
 * - A person's own toolshed names its peers itself: `delegating`, the
 *   operator's `MEMORY_DELEGATING_DIDS`, is then the whole of its peers, the
 *   directory's toolsheds are not, and `readOnlyPeers` is set, so those peers
 *   read as each space's owner and change nothing (04-protocol.md
 *   §4.3.12). The footing is the person's choice of the provider those
 *   identities serve for, not a directory. The list needs the flag, and may
 *   name neither the process identity, which is already of the class, nor
 *   a service DID, which would hold OWNER everywhere.
 *
 * If the operator ALSO listed the process identity in
 * `MEMORY_SERVICE_DIDS`, verbatim wins — it is then an OWNER-class
 * service principal by explicit configuration (scope report flag F1)
 * and the delegating listing is moot; the memory route logs that
 * combination rather than refusing it.
 */
export function memoryAclPrincipalsFor(options: {
  configured: readonly string[];
  processIdentityDid: string;
  serverExecution: boolean;
  /** Whether the deployment's directory lists a DID as a toolshed's identity. */
  listsPeer?: (did: string) => boolean;
  /** The operator's `MEMORY_DELEGATING_DIDS`: a person's toolshed's peers. */
  delegating?: readonly string[];
}): {
  serviceDids: readonly string[];
  delegatingDids: readonly string[];
  isDelegatingPeer?: (did: string) => boolean;
  readOnlyPeers?: true;
} {
  const serviceDids = [...options.configured];
  if (
    !options.serverExecution &&
    !serviceDids.includes(options.processIdentityDid)
  ) {
    serviceDids.push(options.processIdentityDid);
  }
  const delegatingDids = options.serverExecution
    ? [options.processIdentityDid]
    : [];
  const peers = new Set(options.delegating ?? []);
  if (peers.size > 0) {
    if (!options.serverExecution) {
      throw new Error(
        "MEMORY_DELEGATING_DIDS requires server execution: a delegating " +
          "peer reads named instances, which only server execution admits",
      );
    }
    for (const did of peers) {
      if (!isCanonicalEd25519DID(did)) {
        throw new Error(
          `MEMORY_DELEGATING_DIDS lists ${did}, which is not an Ed25519 DID`,
        );
      }
      if (did === options.processIdentityDid) {
        throw new Error(
          "MEMORY_DELEGATING_DIDS lists this process's own identity, which " +
            "is already of the delegating class",
        );
      }
      if (serviceDids.includes(did)) {
        throw new Error(
          `MEMORY_DELEGATING_DIDS and MEMORY_SERVICE_DIDS both list ${did}: ` +
            "a delegating peer only reads, and a service DID holds OWNER on " +
            "every space",
        );
      }
    }
    return {
      serviceDids,
      delegatingDids,
      isDelegatingPeer: (did) => peers.has(did),
      readOnlyPeers: true,
    };
  }
  return {
    serviceDids,
    delegatingDids,
    ...(options.serverExecution && options.listsPeer !== undefined
      ? { isDelegatingPeer: options.listsPeer }
      : {}),
  };
}
