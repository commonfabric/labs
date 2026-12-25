/** Tests use this consumer to distinguish a grant from unendorsed input. */

import {
  type Cfc,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type RequiresIntegrity,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import type { AdminRoleAssignment, Profile } from "./mod.ts";

/** Text that `grant` endorses. The default has no endorsement. */
type Endorsed = Cfc<
  WriteAuthorizedBy<Default<string, "Uncertified">, typeof grant>,
  { ownerPrincipal: CurrentPrincipal; addIntegrity: ["project-admin"] }
>;

/** Isolated assignment so the consuming writes depend only on the endorsement. */
type State = {
  /** Candidate before authorization. */
  input: AdminRoleAssignment<Profile>;

  /** Receipt rolled back if the consumer refuses an uncertified role. */
  receipt: Default<string, "">;

  /** Only the creator can issue an endorsement through `grant`. */
  roleName: Endorsed;

  /** Name of the subject, endorsed together with the role. */
  roleSubject: Endorsed;

  /** Consumer that requires the certified name. */
  usedName: RequiresIntegrity<Default<string, "">, ["project-admin"]>;

  /** Consumer that requires the certified subject. */
  usedSubject: RequiresIntegrity<Default<string, "">, ["project-admin"]>;
};

const grant: (s: State) => Verb<void> = handler<void, State>((_, s) => {
  s.roleName = s.input.displayName;
  s.roleSubject = s.input.subject.name;
});

const otherWriter = handler<void, State>((_, s) => {
  s.roleName = s.input.displayName;
  s.roleSubject = s.input.subject.name;
});

/** Copies the assignment to an ordinary field and to protected ones. */
const use = handler<void, State>((_, s) => {
  s.receipt = s.roleName;
  s.usedName = s.roleName;
  s.usedSubject = s.roleSubject;
});

/** Exercises both sides of the project role's integrity contract. */
export default pattern((s: PatternState<State>) => ({
  grant: grant(s),
  otherWriter: otherWriter(s),
  use: use(s),
  receipt: s.receipt,
  roleName: s.roleName,
  display: s.usedName,
  subjectName: s.usedSubject,
}));
