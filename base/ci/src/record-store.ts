/**
 * Where a repository's test records and selection manifests live, and the
 * area inside a store that the relay creates submissions under. This module
 * imports nothing, so code that reads or writes a store, the dashboard and
 * the test runners included, reaches nothing else of the
 * continuous-integration machinery through it.
 */

/** Where one repository's records and manifests live. */
export interface RecordStore {
  /** The bucket holding both areas. */
  bucket: string;

  /**
   * The area records are submitted to, rolled up under, and that a
   * personal key is scoped by, such as `<key>/test-records`.
   */
  records: string;

  /**
   * The area manifests and the publisher's aggregate are created under,
   * such as `<key>/test-selection`, without the schema segment.
   */
  selection: string;
}

/**
 * What the record tools know about a repository. `Repository` extends it,
 * so a script holding the store's write credentials is handed this alone
 * and loads none of the rest of a repository's description.
 */
export interface RecordsRepository {
  /**
   * The `repo` every record context carries, such as `commonfabric/<key>`,
   * and where its runs and pull requests are found when no workflow run
   * names the repository it is hosted in.
   */
  name: string;

  /** Where its records and manifests live. */
  store: RecordStore;

  /**
   * The directory of test-identity alias files, which join a renamed test
   * to its own history, relative to the root of a working tree.
   */
  aliases: string;
}

/**
 * The store of the repository `commonfabric/<key>` named `name`: the bucket
 * the organization's repositories share, with the areas `<key>/test-records`
 * and `<key>/test-selection`, so no two of them are handed one area.
 *
 * @throws for a name not of that form.
 */
export function commonfabricStore(name: string): RecordStore {
  const [owner, key, ...rest] = name.split("/");
  if (owner !== "commonfabric" || !key || rest.length > 0) {
    throw new Error(
      `\`${name}\` has no record store: a store is derived from a name ` +
        "`commonfabric/<key>`",
    );
  }
  return {
    bucket: "cf-ci-metadata",
    records: `${key}/test-records`,
    selection: `${key}/test-selection`,
  };
}

/** Where the relay creates continuous-integration objects in `store`. */
export function ciSubmissionsPrefix(store: RecordStore): string {
  return `${store.records}/submissions/ci`;
}
