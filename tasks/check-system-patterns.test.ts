import { expect } from "@std/expect";
import { join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { compilerPath } from "./check-row-patterns.ts";
import { fault, refusals, urgentDifferences } from "./check-system-patterns.ts";

/** A pattern whose stored text has the type `note`. */
const source = (note: string) => `
import {
  type Confidential,
  type CurrentPrincipal,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
}]>;
interface State {
  count: number;
  note: ${note};
}
export default pattern((s: PatternState<State>) => ({ count: s.count }));
`;

/** Compares two versions of the pattern. */
async function compared(earlier: string, later: string) {
  const root = await Deno.makeTempDir();
  try {
    const directories: [string, string] = [
      join(root, "earlier"),
      join(root, "later"),
    ];
    for (const [at, text] of [earlier, later].entries()) {
      await Deno.mkdir(directories[at]);
      await Deno.writeTextFile(join(directories[at], "main.tsx"), text);
    }
    const compiler = await compilerPath();
    return await urgentDifferences(directories, [compiler, compiler]);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}

describe("check-system-patterns", () => {
  it("reads each refusal from the output of the server's test", () => {
    const output = `
running 1 test
Home was not updated and keeps its installed version: [upgrade] A(B(1), C(2))

refused Home: [upgrade] A(B(1), C(2))

refused Profile: [compile] main.tsx:3:4 [D18] text
test the_versions_of_the_base_commit_are_updated ... FAILED
`;
    expect(refusals(output)).toEqual([
      { pattern: "Home", reason: "[upgrade] A(B(1), C(2))" },
      { pattern: "Profile", reason: "[compile] main.tsx:3:4 [D18] text" },
    ]);
    expect(refusals("test the_versions_of_the_base_commit_are_updated ... ok"))
      .toEqual([]);
  });

  it("names the pattern, the reason and the field that changed", async () => {
    const differences = await compared(
      source("Private<string>"),
      source("string"),
    );
    const refusal = { pattern: "Home", reason: "[upgrade] Loosened" };
    const text = fault([{ refusal, differences }], "0123456789");
    expect(text).toContain("the version of 0123456789 of these patterns");
    expect(text).toContain("- Home: [upgrade] Loosened\n");
    expect(text).toMatch(
      /^ {4}confidentiality relaxed, floor: field .*\.note$/m,
    );
  });

  it("finds nothing where the later version has no such difference", async () => {
    expect(await compared(source("string"), source("string"))).toEqual([]);
  });

  it("finds nothing where the later version does not compile", async () => {
    expect(await compared(source("string"), source("Missing"))).toEqual([]);
  });
});
