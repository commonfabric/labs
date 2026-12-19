/** The project creator grants roles to profile rows in the shared registry. */

import {
  type Cfc,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import {
  type AdminEntry,
  adminRegistryEntries,
  adminRegistryEveryoneIsAdmin,
  type Profile,
  subjectHasAdminRole,
} from "./mod.ts";

/** Registry state shared by the project, with one lookup per session. */
type State = {
  /** Profiles available for selection. */
  profiles: Default<Profile[], []>;

  /** The creator grants roles through the designated handler. */
  admins: Cfc<
    WriteAuthorizedBy<Default<AdminEntry[], []>, typeof grant>,
    { ownerPrincipal: CurrentPrincipal }
  >;

  /** Optional override of the bootstrap policy. */
  everyoneIsAdmin?: boolean;

  /** Profile under inspection. */
  selected?: PerSession<Profile>;
};

const addProfile = handler<{ name: string }, State>((e, s) => {
  s.profiles.push({ name: e.name });
});

/** Grants an existing profile an endorsed role. */
const grant: (s: State) => Verb<{ subject: Profile }> = handler<
  { subject: Profile },
  State
>(({ subject }, s) => {
  const member = s.profiles.find((r) => r === subject);
  if (member === undefined) throw new Error("Unknown profile");
  if (subjectHasAdminRole(adminRegistryEntries(s), member)) return;
  s.admins.push({ role: { subject: member, displayName: member.name } });
});

/** Selects a local profile for lookup without granting access. */
const select = handler<{ subject: Profile }, State>(({ subject }, s) => {
  const member = s.profiles.find((r) => r === subject);
  if (member === undefined) throw new Error("Unknown profile");
  s.selected = member;
});

/** Exposes separate views of open access and explicit project roles. */
export default pattern((s: PatternState<State>) => ({
  addProfile: addProfile(s),
  grant: grant(s),
  select: select(s),
  names: adminRegistryEntries(s).map((role) => role.displayName),
  profiles: s.profiles,
  hasRole: subjectHasAdminRole(adminRegistryEntries(s), s.selected),
  open: adminRegistryEveryoneIsAdmin(s),
}));
