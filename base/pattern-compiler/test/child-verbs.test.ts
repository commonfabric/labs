import { test } from "@commonfabric/test-support/test";
import { assert, assertEquals } from "@std/assert";
import { fromFileUrl, join } from "@std/path";
import { compilePattern } from "../src/compile.ts";
import { parseFieldLock } from "../src/field-lock.ts";

const source = new URL(
  "../../../row-patterns/samples/poll-option-controls.tsx",
  import.meta.url,
);
const child = new URL("poll-option-controls.child.tsx", source);
const lock = new URL("poll-option-controls.lock.json", source);

test("binds two exported child verbs at one locked application", async () => {
  const fieldLock = parseFieldLock(JSON.parse(await Deno.readTextFile(lock)));
  const result = compilePattern(fromFileUrl(source), fieldLock);
  assert(result.ok, JSON.stringify(result));
  assertEquals(result.childApplications.length, 1);
  assertEquals(result.childApplications[0].verb, "placeMark");
  assertEquals(result.childApplications[0].additionalVerbs, ["removeMark"]);
  const missing = compilePattern(fromFileUrl(source));
  assert(!missing.ok);
  assert(missing.diagnostics[0].message.includes("locked application site"));
});

test("refuses repeated child handlers", async () => {
  const scratch = await Deno.makeTempDir();
  try {
    const entry = join(scratch, "poll-option-controls.tsx");
    await Deno.copyFile(source, entry);
    const authored = await Deno.readTextFile(child);
    const duplicate = authored.replace(
      "[castVote, clearMyVote]",
      "[castVote, castVote]",
    );
    assert(duplicate !== authored);
    await Deno.writeTextFile(
      join(scratch, "poll-option-controls.child.tsx"),
      duplicate,
    );
    const result = compilePattern(entry, undefined, true);
    assert(!result.ok);
    assert(
      result.diagnostics[0].message.includes(
        "Bind distinct exported child handlers",
      ),
      JSON.stringify(result),
    );
  } finally {
    await Deno.remove(scratch, { recursive: true });
  }
});
