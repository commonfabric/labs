/** Tests use this consumer to distinguish a grant from unendorsed input. */

import {
  type Cfc,
  type CurrentPrincipal,
  handler,
  pattern,
  type PatternState,
  type RequiresIntegrity,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import type { AdminRoleAssignment, Profile, ProjectRole } from "./mod.ts";

/** Isolated assignment so the consuming write depends only on its endorsement. */
type State = {
  /** Candidate before authorization. */
  input: AdminRoleAssignment<Profile>;

  /** Receipt rolled back if the consumer refuses an uncertified role. */
  receipt: AdminRoleAssignment<Profile>;

  /** Only the creator can issue an endorsement through `grant`. */
  role: Cfc<
    WriteAuthorizedBy<ProjectRole, typeof grant>,
    { ownerPrincipal: CurrentPrincipal }
  >;

  /** Consumer that requires the certified pair. */
  used: RequiresIntegrity<AdminRoleAssignment<Profile>, ["project-admin"]>;
};

const grant: (s: State) => Verb<void> = handler<void, State>((_, s) => {
  s.role = s.input;
});

const otherWriter = handler<void, State>((_, s) => {
  s.role = s.input;
});

/** Copies the same assignment to an ordinary and a protected field. */
const use = handler<void, State>((_, s) => {
  const assignment: AdminRoleAssignment<Profile> = s.role;
  s.receipt = assignment;
  s.used = assignment;
});

/** Exercises both sides of the project role's integrity contract. */
export default pattern((s: PatternState<State>) => ({
  grant: grant(s),
  otherWriter: otherWriter(s),
  use: use(s),
  receipt: s.receipt.displayName,
  roleName: s.role.displayName,
  display: s.used.displayName,
  subjectName: s.used.subject.name,
}));
