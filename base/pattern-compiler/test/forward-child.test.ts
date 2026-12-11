import { test } from "@commonfabric/test-support/test";
import { assert } from "@std/assert";
import { join } from "@std/path";
import { compilePattern } from "../src/compile.ts";
import { parseFieldLock } from "../src/field-lock.ts";

const playable = new URL("../../../row-patterns/playable/", import.meta.url);

test("requires a forwarded child to use the current row for its owner and index", async () => {
  const name = "lunch_poll.tsx";
  const component = "lunch-poll-option-card.child.tsx";
  const lock = parseFieldLock(JSON.parse(
    await Deno.readTextFile(new URL("lunch_poll.lock.json", playable)),
  ));
  const parent = await Deno.readTextFile(new URL(name, playable));
  const card = await Deno.readTextFile(new URL(component, playable));
  const scratch = await Deno.makeTempDir();
  try {
    const source = join(scratch, name);
    await Deno.writeTextFile(source, parent);
    await Deno.writeTextFile(
      join(scratch, component),
      card.replace(
        "verbs.clearMyVote({})",
        'verbs.clearMyVote({ optionId: "other-row" })',
      ),
    );
    const override = compilePattern(source, lock);
    assert(!override.ok);
    assert(
      override.diagnostics[0].message.includes(
        "The current row supplies the child owner",
      ),
      JSON.stringify(override),
    );

    await Deno.writeTextFile(join(scratch, component), card);
    await Deno.writeTextFile(
      source,
      parent.replace("index={index}", "index={0}"),
    );
    const badIndex = compilePattern(source, lock);
    assert(!badIndex.ok);
    assert(
      badIndex.diagnostics[0].message.includes("current row index"),
      JSON.stringify(badIndex),
    );
  } finally {
    await Deno.remove(scratch, { recursive: true });
  }
});
