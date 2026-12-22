/** Reads and creates the JSON plan locks that the compiler and server accept. */

/** Names in use and the IDs that no later declaration can take. */
export type LockNamespace = {
  active: Record<string, number>;
  retired: number[];
};

/** The permanent IDs of one lineage, as the compiler writes them. */
export type PlanLock = {
  version: 1;
  lineage: string;
  relations: LockNamespace;
  fields: Record<string, LockNamespace>;
  derivedSites: LockNamespace;
  handlers: LockNamespace;
  views: LockNamespace;
  templates: LockNamespace;
  exports: LockNamespace;
  policies: LockNamespace;
};

/** Returns the file contents of a lock that has assigned no IDs yet. */
export function emptyPlanLock(lineage: string): string {
  const namespace: LockNamespace = { active: {}, retired: [] };
  const lock: PlanLock = {
    version: 1,
    lineage,
    relations: namespace,
    fields: {},
    derivedSites: namespace,
    handlers: namespace,
    views: namespace,
    templates: namespace,
    exports: namespace,
    policies: namespace,
  };
  return JSON.stringify(lock, null, 2) + "\n";
}
