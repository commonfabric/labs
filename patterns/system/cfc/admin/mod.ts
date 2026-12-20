/** Admin assignments bind a display name to a profile row at grant time. */

import type { AddIntegrity } from "@commonfabric/pattern-language";

/** The identity of a profile is its row reference. */
export interface Profile {
  /** Current name, which multiple profiles may share. */
  readonly name: string;
}

/** Subject of a project role. */
export type AdminSubject = Profile;

/** Assignment before the registry endorses it. */
export type AdminRoleAssignment<Subject extends AdminSubject> = {
  /** Profile that holds the role. */
  readonly subject: Subject;

  /** Name shown when the role was granted. */
  readonly displayName: string;
};

/** Adds the registry's endorsement on an authorized write. */
export type ActiveAdminRole<
  Subject extends AdminSubject,
  Integrity extends string,
> = AddIntegrity<AdminRoleAssignment<Subject>, readonly [Integrity]>;

/** Endorsed assignment for a project. */
export type ProjectRole = ActiveAdminRole<Profile, "project-admin">;

/** The endorsement covers the entire assignment inside each roster row. */
export interface AdminEntry {
  /** Subject and name certified together. */
  readonly role: ProjectRole;
}

/** Registry with a default empty relation and an optional access decision. */
export type AdminRegistryStoredValue<Entry> = {
  /** Assignments in grant order. */
  readonly admins: readonly Entry[];

  /** Overrides the default based on the roster size. */
  readonly everyoneIsAdmin?: boolean;
};

/** Registry holding the project's endorsed assignments. */
export type AdminRegistryValue = AdminRegistryStoredValue<AdminEntry>;

/** Returns the roles in grant order. */
export const adminRegistryEntries = (
  registry: AdminRegistryValue,
): ProjectRole[] => registry.admins.map((row) => row.role);

/** Opens an empty registry by default and a populated one by explicit consent. */
export const adminRegistryEveryoneIsAdmin = (
  registry: AdminRegistryValue,
): boolean =>
  registry.everyoneIsAdmin === true ||
  (registry.everyoneIsAdmin !== false && registry.admins.length === 0);

/** Finds the first grant to this particular profile, if present. */
export const activeAdminRoleForSubject = (
  roles: readonly ProjectRole[],
  subject: Profile | undefined,
): ProjectRole | undefined =>
  subject === undefined
    ? undefined
    : roles.find((row) => row.subject === subject);

/** Tests explicit membership independently of the registry's open policy. */
export const subjectHasAdminRole = (
  roles: readonly ProjectRole[],
  subject: Profile | undefined,
): boolean => activeAdminRoleForSubject(roles, subject) !== undefined;
