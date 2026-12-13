/** Binds one harness run to its signer and the authority sent in Open. */

import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import type { CfcConfClause } from "@commonfabric/runner/cfc";

import {
  decodeDelegation,
  type Delegation,
  encodeDelegation,
  encodeScope,
  fullScope,
  type LabelBound,
  SigningKey,
  verifyChain,
} from "../../../row-client/src/identity/mod.ts";
import { cfcObservationFitsBound } from "../cfc-observation-policy.ts";

/** Authority supplied by the trusted run, outside model arguments. */
export interface AgentSession {
  /** The agent's own principal key. */
  readonly key: SigningKey;

  /** Directory target selected by the run. The space is a canonical DID. */
  readonly directory?: {
    readonly space: string;
    readonly entity: string;

    /** A configured single-space root requires live demand during description. */
    readonly rootViewId?: number;
  };

  /** Maximum wait for a response before reporting an unsettled operation. */
  readonly timeoutMs?: number;

  /** Private directory shared with the trusted review surface. */
  readonly proposalDirectory?: string;

  /** Signed links from the issuer to this agent. */
  readonly delegationChain?: readonly Delegation[];

  /** Canonically ordered user DIDs. An empty list permits public reads only. */
  readonly readBound?: LabelBound;

  /** Additional local check against admitted revocations. Unknown fails closed. */
  readonly revoked?: (link: Delegation) => boolean | undefined;
}

/** Actions that always need the owner's gesture on a trusted surface. */
export function requiresGesture(name: string) {
  return ["grant", "revoke", "delete", "record-delegation", "revoke-delegation"]
    .includes(name);
}

/** Verifies a snapshot so later edits cannot change the scope sent to the peer. */
export function verifyAgentSession(
  agent: AgentSession,
  ceiling: readonly CfcConfClause[],
) {
  const { key, revoked, readBound, timeoutMs = 30000 } = agent;
  if (
    !Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 2147483647
  ) throw new RangeError("Invalid row timeout");
  const chain = (agent.delegationChain ?? []).map(encodeDelegation);
  const links = chain.map(decodeDelegation);
  const inherited = links.at(-1)?.scope ?? fullScope;
  const stated = readBound === undefined ? undefined : {
    ...inherited,
    reads: readBound,
    further: false,
  };
  const denied = (link: Delegation) =>
    revoked !== undefined && revoked(structuredClone(link)) !== false;
  const authority = verifyChain(
    links,
    key.did,
    stated,
    BigInt(Date.now()),
    denied,
  );
  if (
    links.length && (!authority.actsFor || authority.principal !== key.did ||
      authority.issuer === key.did || links.some((link) =>
        link.kind !== "acts-for"
      ))
  ) {
    throw new Error("Expected an agent acts-for chain");
  }
  if (
    links.some(({ scope }) =>
      scope.verbs !== "all" &&
      scope.verbs.some(([, name]) => requiresGesture(name))
    )
  ) {
    throw new Error("Cannot delegate a reviewed action");
  }
  const { scope } = authority;
  // A run can name user clauses as atoms or as their compact DID strings.
  const reads = scope.reads?.map((subject) =>
    ceiling.includes(subject) ? subject : { type: CFC_ATOM_TYPE.User, subject }
  );
  if (
    !Array.isArray(ceiling) ||
    (reads && !cfcObservationFitsBound(reads, ceiling))
  ) {
    throw new Error("Session read bound exceeds run ceiling");
  }
  return {
    key,
    chain,
    timeoutMs,
    directory: agent.directory && { ...agent.directory },
    scope,
    reads,
    stated: stated && encodeScope(scope),
    issuer: authority.issuer,
    delegationIds: links.map((link) => link.id.toHex()),

    /** Checks mutable authority at use time, including after waiting for a reply. */
    live() {
      const now = BigInt(Date.now());
      if (
        links.some((link) =>
          denied(link) || now < link.notBefore ||
          link.expires === undefined || now >= link.expires
        )
      ) {
        throw new Error("Row session lost authority");
      }
    },
  };
}

/** Loads the signer's seed and the canonical signed links from trusted configuration. */
export async function loadAgent(seedFile: string, chain: readonly string[]) {
  return {
    key: new SigningKey(await Deno.readFile(seedFile)),
    delegationChain: chain.map((hex) =>
      decodeDelegation(Uint8Array.fromHex(hex))
    ),
  };
}
