/**
 * The record of a browsing scope, which outlives the job that wrote it
 * wherever the scope's locked-down sessions do: which of them the scope's main
 * agents opened and did not close, a label for that, and a label for each
 * session. The scope label only grows while a job holds the record. A session
 * label grows until the session closes, when the record drops it. An embedder
 * can omit sessions no later job can reach or discard the record between jobs.
 */

import {
  cfcCanonicalClauseDigest,
  type CfcConfClause,
  normalizeClause,
} from "../labels.ts";

/** A locked-down session of a browsing scope, and the site it is bound to. */
export interface BrowsingScopeSession {
  name: string;
  site: string;
}

/** The record of one browsing scope; see the file header. */
export interface BrowsingScopeRecord {
  /** The locked-down sessions opened in the scope and not closed. */
  sessions(): readonly BrowsingScopeSession[];

  /** Records that `session` was opened. */
  opened(session: BrowsingScopeSession): void;

  /** Records that the session named `name` was closed. */
  closed(name: string): void;

  /**
   * The label of the session named `session`, or of which sessions there are,
   * and empty when nothing has been joined to it.
   */
  labelOf(session: string | undefined): readonly CfcConfClause[];

  /** Joins `clauses` to the label {@link labelOf} gives for `session`. */
  join(session: string | undefined, clauses: readonly CfcConfClause[]): void;
}

/** A scope's record that ends with the run that holds it. */
export class MemoryScopeRecord implements BrowsingScopeRecord {
  #labels = new Map<string | undefined, Map<string, CfcConfClause>>();
  #sessions = new Map<string, BrowsingScopeSession>();

  sessions(): readonly BrowsingScopeSession[] {
    return [...this.#sessions.values()];
  }

  opened(session: BrowsingScopeSession): void {
    this.#sessions.set(session.name, session);
  }

  closed(name: string): void {
    this.#sessions.delete(name);
    this.#labels.delete(name);
  }

  labelOf(session: string | undefined): readonly CfcConfClause[] {
    return [...this.#labels.get(session)?.values() ?? []];
  }

  join(session: string | undefined, clauses: readonly CfcConfClause[]): void {
    const label = this.#labels.get(session) ?? new Map();
    this.#labels.set(session, label);
    for (const clause of clauses) {
      label.set(cfcCanonicalClauseDigest(clause), normalizeClause(clause));
    }
  }
}
