/** Synchronous runtime binding for the authored integrity guard. */

import type { members, Principal } from "./authoring.ts";

/** The originating row and field path of an authored read. */
export interface PlainFieldRead {
  readonly row: unknown;
  readonly field: string;
}

/** Supplies integrity evidence for a read in a plain-evaluation fixture. */
export type PlainEvalIntegrityGuard =
  & ((
    value: unknown,
    read?: PlainFieldRead,
  ) => boolean)
  & {
    principals?: PlainPrincipalReader;
    members?: typeof members;
    role?: (ref?: object) => "sender" | "reader" | "writer" | "owner";
  };

type Kind = "authored-by" | "represents-principal";

/** A harness supplies only the atoms visible at this read. */
export type PlainPrincipalReader = (
  value: unknown,
  kind: Kind,
  read?: PlainFieldRead,
) => Iterable<Principal>;

/** Reads evidence by origin so equal scalar values can have different labels. */
export function readPlainPrincipal(
  value: unknown,
  kind: Kind,
  read?: PlainFieldRead,
): Principal | undefined {
  const subjects = new Set(activeGuard?.principals?.(value, kind, read));
  return subjects.size === 1 ? subjects.values().next().value : undefined;
}

let activeGuard: PlainEvalIntegrityGuard | undefined;

/** Resolves the current member relation supplied for this read. */
export function readPlainMembers(ref?: object): ReturnType<typeof members> {
  if (!activeGuard?.members) {
    throw new Error("members requires a member list in plain evaluation");
  }
  return activeGuard.members(ref);
}

/** Resolves a role from the fixture for the current viewer only. */
export function readPlainRole(ref?: object) {
  if (!activeGuard?.role) {
    throw new Error("myRole requires a viewer role in plain evaluation");
  }
  return activeGuard.role(ref);
}

/** Runs a fixture with its own integrity guard for the duration of the call. */
export function withPlainEvalIntegrity<Output>(
  guard: PlainEvalIntegrityGuard | undefined,
  run: () => Output,
): Output {
  const previous = activeGuard;
  activeGuard = guard;
  try {
    return run();
  } finally {
    activeGuard = previous;
  }
}

/** Checks integrity using the evidence supplied by the current fixture. */
export function checkPlainEvalIntegrity(
  value: unknown,
  read?: PlainFieldRead,
): boolean {
  if (activeGuard === undefined) {
    throw new Error("`hasIntegrity` requires a guard inside plain evaluation");
  }
  return activeGuard(value, read);
}
