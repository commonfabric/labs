/**
 * What a browser host says it can do as a job starts: whether it keeps
 * sessions, which decides whether a job browses in them or through a
 * `browser` child on the host's unnamed session, and whether it keeps the
 * browsing scopes the harness mints for reading runs (CFC BD36).
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";

/**
 * Whether `declaration`, what a host says of itself as a job starts, says that
 * it keeps sessions.
 */
export const declaresBrowsingSessions = (declaration: unknown): boolean =>
  isObjectNotArray(declaration) && declaration.sessions === true;

/**
 * Whether `declaration` says that the host keeps sessions and the browsing
 * scopes the harness mints, as `{"sessions": true, "scopes": true}`. A host
 * that does not say so ignores a request's `scope`, so the harness starts no
 * reading run in it.
 */
export const declaresBrowsingScopes = (declaration: unknown): boolean =>
  declaresBrowsingSessions(declaration) && isObjectNotArray(declaration) &&
  declaration.scopes === true;
