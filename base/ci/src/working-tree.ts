/**
 * Where an entry point finds the working tree it reads a repository's files
 * from, and the test-identity aliases that tree holds.
 */

import { join } from "@std/path";
import {
  type AliasResolver,
  loadAliasResolver,
  repositoryRoot,
} from "@commonfabric/test-support/records";
import type { RecordsRepository } from "./record-store.ts";

/**
 * The root of the working tree the current directory lies in, with every
 * symbolic link resolved, as `CF_TEST_ROOT` names it, or throws.
 */
export function workingTreeRoot(): string {
  const root = repositoryRoot();
  if (root === undefined) {
    throw new Error(`\`${Deno.cwd()}\` is inside no working tree`);
  }
  return Deno.realPathSync(root);
}

/**
 * The resolver of `repository`'s test-identity aliases in the working tree at
 * `root`, which `loadAliasResolver()` throws for where that tree has none.
 */
export function loadAliases(
  repository: RecordsRepository,
  root: string,
): Promise<AliasResolver> {
  return loadAliasResolver(join(root, repository.aliases));
}
