/**
 * Whether a browser host keeps sessions, which decides whether a job browses in
 * them or through a `browser` child on the host's unnamed session.
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";

/**
 * Whether `declaration`, what a host says of itself as a job starts, says that
 * it keeps sessions.
 */
export const declaresBrowsingSessions = (declaration: unknown): boolean =>
  isObjectNotArray(declaration) && declaration.sessions === true;
