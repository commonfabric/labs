import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  close,
  type Engine,
  open,
  recordedRootDelegation,
  recordRootDelegation,
} from "../v2/engine.ts";

describe("engine", () => {
  let engine: Engine;
  let path: string;

  beforeEach(async () => {
    path = await Deno.makeTempFile({ suffix: ".sqlite" });
    engine = await open({ url: toFileUrl(path) });
  });

  afterEach(async () => {
    close(engine);
    await Deno.remove(path);
  });

  describe("root delegation", () => {
    it("returns no root delegation before one is recorded, and the first one recorded after", () => {
      expect(recordedRootDelegation(engine)).toBeUndefined();

      recordRootDelegation(engine, "bafy-root-a");
      recordRootDelegation(engine, "bafy-root-b");

      expect(recordedRootDelegation(engine)).toBe("bafy-root-a");
    });

    it("throws on a second row", () => {
      recordRootDelegation(engine, "bafy-root");

      expect(() =>
        engine.database.prepare(
          "INSERT INTO root_delegation (singleton, cid) VALUES (2, 'bafy-other')",
        ).run()
      ).toThrow(/CHECK/);
    });
  });
});
