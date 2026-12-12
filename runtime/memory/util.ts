import { VerifierIdentity } from "@commonfabric/identity";
import {
  DID_PREFIX,
  hasPrincipalMethod,
  isDID,
} from "@commonfabric/identity/did";

import type { AsyncResult, DID } from "./interface.ts";
import type { PrincipalDID } from "@commonfabric/identity/did";

/**
 * Parses a DID string into an Identity
 */
export const fromDID = async <ID extends PrincipalDID>(
  id: ID | DID | string,
): AsyncResult<VerifierIdentity<ID>, SyntaxError> => {
  if (!isDID(id)) {
    return {
      error: new SyntaxError(
        `Invalid DID "${id}", must start with "${DID_PREFIX}"`,
      ),
    };
  } else if (!hasPrincipalMethod(id)) {
    return {
      error: new SyntaxError(
        `Invalid DID "${id}", only a principal's "did:key:" or "did:peer:3" ` +
          "is supported",
      ),
    };
  } else {
    try {
      return { ok: await VerifierIdentity.fromDid(id as ID) };
    } catch (e) {
      return { error: new SyntaxError(`Invalid DID "${id}", ${e}`) };
    }
  }
};
