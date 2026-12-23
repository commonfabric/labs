export {
  decodeDelegation,
  type Delegation,
  delegationCid,
  delegationCovers,
  DelegationError,
  type DelegationFields,
  type DelegationPayload,
  issueDelegation,
  MLDSA65_DAG_CBOR_VARSIG,
  verifyDelegation,
} from "./delegation.ts";
export {
  decodeDelegationChains,
  DELEGATION_CHAIN_FORMAT,
  encodeDelegationChains,
} from "./delegation-chain-text.ts";
export { Identity, MLDSA65_ALG, VerifierIdentity } from "./identity.ts";
export * from "./interface.ts";
export { isPrincipalDID } from "./peer.ts";
