export { isCanonicalEd25519DID } from "./ed25519/utils.ts";
export { PassKey } from "./pass-key.ts";
export {
  decodeDelegation,
  type Delegation,
  delegationCid,
  delegationCovers,
  DelegationError,
  type DelegationFields,
  type DelegationPayload,
  ED25519_DAG_CBOR_VARSIG,
  issueDelegation,
  MLDSA65_DAG_CBOR_VARSIG,
  verifyDelegation,
} from "./delegation.ts";
export {
  decodeDelegationChains,
  DELEGATION_CHAIN_FORMAT,
  encodeDelegationChains,
} from "./delegation-chain-text.ts";
export {
  BEFORE_CUT_OVER,
  BOUND_ED25519_ALG,
  type Ed25519PrincipalSigning,
  Identity,
  type IdentityCreateConfig,
  MLDSA65_ALG,
  type VerificationPolicy,
  VerifierIdentity,
  verifySignatureSync,
} from "./identity.ts";
export {
  keyPairFromRealmValue,
  realmValueFromKeyPair,
} from "./key-pair-transport.ts";
export { KeyStore } from "./key-store.ts";
export * from "./interface.ts";
export { legacySpaceDid } from "./legacy-space.ts";
export { hasPrincipalDIDShape, isPrincipalDID } from "./principal.ts";
export { isMldsa65Did } from "./principals/mldsa65-principal.ts";
export {
  bindingStatement,
  BOUND_SIGNATURE_LENGTH,
  ED25519_SIGNATURE_LENGTH,
  MLDSA65_PRINCIPAL_SIGNATURE_LENGTH,
  signatureKindOf,
} from "./principals/principal-signature.ts";
export { createSession, type Session } from "./session.ts";
