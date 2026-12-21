/** Stages focused pattern tests with the declarations from each rewrite. */

import { fromFileUrl, join } from "@std/path";

import { run } from "./native.ts";

const core = new URL("../../../../runtime/core/", import.meta.url);
const fixtures = new URL("cf/tests/fixtures/parity/", core);
const rewrites = new URL("../../patterns/", core);

/** Reads the current checkout so a change to a rewrite reaches its tests. */
function source(file: string) {
  return Deno.readTextFile(new URL(file, rewrites));
}

/** Projects the paging handler and its single state field out of the chat catalog. */
async function paging() {
  const main = await source("system/fabrichat/main.tsx");
  const rows = await source("system/fabrichat/rows.tsx");
  const handler = main.match(/^export const earlier = handler[^]*?^\);/m)?.[0];
  const count = rows.match(/^\s*count: PerSession<.*>;/m)?.[0];
  if (!handler || !count) {
    throw new Error("Missing FabriChat paging declarations");
  }
  return `import { handler, type Default, type PerSession } from "@commonfabric/pattern-language";
export interface Chat {
${count}
}
${handler}
`;
}

/**
 * Runs the native tests in a closed import tree. The fixtures live in the
 * Cargo workspace so Deno never evaluates their declaration-only imports.
 */
export async function patternTests() {
  const dir = await Deno.makeTempDir();
  try {
    const entries = [];
    for (const item of Deno.readDirSync(fixtures)) {
      if (!item.isFile) continue;
      const target = join(dir, item.name);
      await Deno.copyFile(new URL(item.name, fixtures), target);
      if (/\.test\.tsx?$/.test(item.name)) entries.push(target);
    }
    for (const file of ["main.tsx", "profile.fixture.tsx"]) {
      await Deno.copyFile(
        new URL("apps/lunch-poll/" + file, rewrites),
        join(dir, file),
      );
    }
    for (const file of ["ui.tsx", "board.ts", "audit.ts"]) {
      await Deno.writeTextFile(
        join(dir, file),
        await source("apps/topics/" + file),
      );
    }
    for (const file of ["model.ts", "cards.tsx", "inbox.ts"]) {
      await Deno.copyFile(
        new URL("system/home/" + file, rewrites),
        join(dir, file),
      );
    }
    await Deno.writeTextFile(join(dir, "paging.ts"), await paging());
    return await runTests(entries.sort());
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

async function runTests(entries: string[]) {
  const [output] = await run("cargo", [
    "run",
    "--quiet",
    "--locked",
    "--bin",
    "cf",
    "--",
    "test",
    "--json",
    "--seed",
    "42",
    ...entries,
  ]);
  return JSON.parse(output) as {
    seed: number;
    kind: string;
    tests: { name: string; passed: boolean }[];
  };
}

/** The pattern runner supplies the external references that the shell resolves. */
export async function callbackTests() {
  const dir = await Deno.makeTempDir();
  try {
    for (
      const file of [
        "model.ts",
        "cards.tsx",
        "inbox.ts",
        "main.tsx",
        "profile.fixture.tsx",
      ]
    ) {
      await Deno.copyFile(
        new URL("system/home/" + file, rewrites),
        join(dir, file),
      );
    }
    const test = join(dir, "profiles.test.tsx");
    await Deno.copyFile(new URL("support/profiles.test.tsx", fixtures), test);
    // Check session allocation, retention, grant decisions and writer refusals
    // on the shipped fixtures as well as on the installed callback controls.
    const chat = new URL("system/fabrichat/", rewrites);
    return await runTests([
      test,
      ...["starts.test.tsx", "multispace.test.tsx"].map((name) =>
        fromFileUrl(new URL(name, chat))
      ),
    ]);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
