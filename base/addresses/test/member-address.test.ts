import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { parseFabricUrl } from "../src/fabric-url.ts";

describe("a collection member URL", () => {
  it("reads the topic number as a member of the named space's collection", () => {
    const target = parseFabricUrl("https://demo.test/group/top/2884", {
      hosts: ["demo.test"],
    });
    expect(target?.space).toBe("group");
    expect(target?.slug).toBe("top");
    expect(target?.path).toEqual(["2884"]);
  });
});
