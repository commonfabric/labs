import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  ciSubmissionsPrefix,
  commonfabricStore,
  type RecordStore,
} from "./record-store.ts";

const STORE: RecordStore = {
  bucket: "bakery-bucket",
  records: "bakery/test-records",
  selection: "bakery/test-selection",
};

describe("record-store", () => {
  describe("commonfabricStore()", () => {
    it("derives the shared bucket and both areas from the repository's key", () => {
      expect(commonfabricStore("commonfabric/bakery")).toEqual({
        bucket: "cf-ci-metadata",
        records: "bakery/test-records",
        selection: "bakery/test-selection",
      });
      expect(commonfabricStore("commonfabric/oven").records)
        .toBe("oven/test-records");
    });

    it("throws for a name outside the organization or not of two parts", () => {
      for (
        const name of [
          "someone/bakery",
          "commonfabric",
          "commonfabric/",
          "commonfabric/bakery/oven",
        ]
      ) {
        expect(() => commonfabricStore(name)).toThrow("has no record store");
      }
    });
  });

  describe("ciSubmissionsPrefix()", () => {
    it("is the continuous-integration area under the store's records area", () => {
      expect(ciSubmissionsPrefix(STORE))
        .toBe("bakery/test-records/submissions/ci");
      expect(ciSubmissionsPrefix({ ...STORE, records: "oven/records" }))
        .toBe("oven/records/submissions/ci");
    });
  });
});
