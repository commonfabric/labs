import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { changedSince, statusEntries } from "./clean-tree.ts";

describe("clean-tree", () => {
  it("keeps a moved file's source path whole, whatever it holds", () => {
    expect(statusEntries("")).toEqual([]);
    expect(
      statusEntries(" M deno.lock\0R  new.ts\0my old.ts\0C  copy.ts\0src.ts\0"),
    ).toEqual([
      " M deno.lock",
      "R  new.ts\0my old.ts",
      "C  copy.ts\0src.ts",
    ]);
    // a path with spaces, which -z leaves unquoted
    expect(statusEntries(" M a b.ts\0")).toEqual([" M a b.ts"]);
  });

  it("names nothing when the checkout is as the lane found it", () => {
    const edited = { status: " M deno.lock\0", diff: "-a\n+b\n" };
    expect(changedSince({ status: "", diff: "" }, { status: "", diff: "" }))
      .toEqual([]);
    expect(changedSince(edited, edited)).toEqual([]);
  });

  it("names each file whose change appeared, went, or moved, both sides of a rename", () => {
    const clean = { status: "", diff: "" };
    expect(
      changedSince(clean, {
        status: " M deno.lock\0R  new.ts\0my old.ts\0",
        diff: "…",
      }),
    ).toEqual(["deno.lock", "my old.ts", "new.ts"]);
    expect(
      changedSince({ status: " M deno.lock\0", diff: "-a\n+b\n" }, clean),
    ).toEqual(["deno.lock"]);
  });

  it("names every changed file when only what they hold moved", () => {
    expect(
      changedSince(
        { status: " M a.ts\0 M b.ts\0", diff: "-a\n+b\n" },
        { status: " M a.ts\0 M b.ts\0", diff: "-a\n+c\n" },
      ),
    ).toEqual(["a.ts", "b.ts"]);
  });
});
