/**
 * The roles a pattern index member can have. An `admin` may call every
 * route. A `user` publishes, searches and reads. An `admitter` may call only
 * `admitKey`, which makes `user` members invited by it, `removeMember`, for
 * the members it admitted, `whoami`, and, like any member, `moveRoot`: it is
 * the role for a service that admits people.
 */

/** The roles `admitKey` can give; no call makes an `admin`. */
export const PATTERN_INDEX_ADMIT_ROLES = ["user", "admitter"] as const;

const PATTERN_INDEX_ROLES = ["admin", ...PATTERN_INDEX_ADMIT_ROLES] as const;

export type PatternIndexAdmitRole = typeof PATTERN_INDEX_ADMIT_ROLES[number];

export type PatternIndexRole = typeof PATTERN_INDEX_ROLES[number];

export const isPatternIndexAdmitRole = (
  value: unknown,
): value is PatternIndexAdmitRole =>
  PATTERN_INDEX_ADMIT_ROLES.some((role) => role === value);

export const isPatternIndexRole = (
  value: unknown,
): value is PatternIndexRole =>
  PATTERN_INDEX_ROLES.some((role) => role === value);
