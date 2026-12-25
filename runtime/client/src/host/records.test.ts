import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { binaryRecords } from "./records.ts";

describe("binaryRecords", () => {
  it("moves a record from one key to another in one step", async () => {
    const records = binaryRecords({});
    await records.write("old", 1);

    const before = await records.updateAll(
      ["old", "new"],
      ([old]) => [undefined, old],
    );

    expect(before).toEqual([1, undefined]);
    expect(await records.readAll(["old", "new"])).toEqual([undefined, 1]);
  });

  it("changes no record where one of the values cannot be stored", async () => {
    const records = binaryRecords({});
    await records.write("old", 1);

    await expect(
      records.updateAll(["old", "new"], () => [undefined, () => {}]),
    ).rejects.toThrow();

    expect(await records.readAll(["old", "new"])).toEqual([1, undefined]);
  });
});
