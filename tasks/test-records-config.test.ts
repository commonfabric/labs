import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import {
  ALIAS_DIRECTORY,
  CI_WORKFLOW,
  DATASET_PREFIXES,
  LABS_STORE,
  parsePersonalKeyFile,
  REPO,
  REPORTING_REPOSITORIES,
} from "./test-records-config.ts";
import { ALIAS_FILE_SUFFIX } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";

/** The root of this checkout. */
const ROOT = fromFileUrl(new URL("..", import.meta.url));

const KEY = {
  client_email: "test-records-gh-octocat@proj.iam.gserviceaccount.com",
  private_key: "-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----\n",
  token_uri: "https://oauth2.googleapis.com/token",
};

describe("test-records-config", () => {
  describe("REPO", () => {
    it("names this repository", () => {
      expect(REPO).toBe("commonfabric/labs");
    });
  });

  describe("LABS_STORE", () => {
    it("keeps both areas in the infra-managed bucket", () => {
      expect(LABS_STORE).toEqual({
        bucket: "cf-ci-metadata",
        records: "labs/test-records",
        selection: "labs/test-selection",
      });
    });
  });

  describe("DATASET_PREFIXES", () => {
    it("submits records only where a minted key can write", () => {
      expect(DATASET_PREFIXES).toContain(LABS_STORE.records);
      expect(DATASET_PREFIXES).not.toContain(LABS_STORE.selection);
    });

    it("holds the records area of each reporting repository", () => {
      expect(REPORTING_REPOSITORIES).toContain(REPO);
      expect(DATASET_PREFIXES).toEqual(
        REPORTING_REPOSITORIES.map((name) =>
          `${name.slice("commonfabric/".length)}/test-records`
        ),
      );
      expect(DATASET_PREFIXES).toContain("cfs/test-records");
      expect(DATASET_PREFIXES).not.toContain("cfs/test-selection");
    });
  });

  describe("ALIAS_DIRECTORY", () => {
    it("names a directory of this checkout holding alias files", async () => {
      const names: string[] = [];
      for await (const entry of Deno.readDir(join(ROOT, ALIAS_DIRECTORY))) {
        names.push(entry.name);
      }
      expect(names.some((name) => name.endsWith(ALIAS_FILE_SUFFIX))).toBe(
        true,
      );
    });
  });

  describe("CI_WORKFLOW", () => {
    it("names a workflow this checkout holds that runs the lanes", async () => {
      const text = await Deno.readTextFile(
        join(ROOT, ".github/workflows", CI_WORKFLOW),
      );
      expect(text).toContain("tasks/ci.ts lane");
    });
  });

  describe("parsePersonalKeyFile()", () => {
    it("returns the key with the username field it carries", () => {
      const parsed = parsePersonalKeyFile(
        JSON.stringify({ ...KEY, cf_username: "long-name-with-hash" }),
      );
      expect(parsed?.cf_username).toBe("long-name-with-hash");
    });

    it("returns the username parsed from the account email otherwise", () => {
      expect(parsePersonalKeyFile(JSON.stringify(KEY))?.cf_username).toBe(
        "octocat",
      );
    });

    it("returns the key's id when the file carries one", () => {
      const ID = "0123456789abcdef0123456789abcdef01234567";
      expect(
        parsePersonalKeyFile(JSON.stringify({ ...KEY, private_key_id: ID }))
          ?.private_key_id,
      ).toBe(ID);
      // An id that is not one could only make every mint refuse it.
      expect(
        parsePersonalKeyFile(JSON.stringify({ ...KEY, private_key_id: "ab" })),
      ).not.toHaveProperty("private_key_id");
      expect(parsePersonalKeyFile(JSON.stringify(KEY))).not.toHaveProperty(
        "private_key_id",
      );
      expect(
        parsePersonalKeyFile(JSON.stringify({ ...KEY, private_key_id: 7 })),
      ).not.toHaveProperty("private_key_id");
    });

    it("returns undefined for a key with no derivable username", () => {
      const parsed = parsePersonalKeyFile(
        JSON.stringify({ ...KEY, client_email: "other@proj.example" }),
      );
      expect(parsed).toBeUndefined();
    });

    it("returns undefined for malformed JSON", () => {
      expect(parsePersonalKeyFile("{nope")).toBeUndefined();
    });

    it("returns undefined for JSON that is not an object", () => {
      expect(parsePersonalKeyFile('"octocat"')).toBeUndefined();
      expect(parsePersonalKeyFile("null")).toBeUndefined();
    });

    it("returns undefined for any token endpoint but Google's", () => {
      expect(parsePersonalKeyFile(JSON.stringify({
        ...KEY,
        token_uri: "http://oauth2.googleapis.com/token",
      }))).toBeUndefined();
      expect(parsePersonalKeyFile(JSON.stringify({
        ...KEY,
        token_uri: "https://oauth2.example/token",
      }))).toBeUndefined();
    });
  });
});
