import { test } from "@commonfabric/test-support/test";
import { assert } from "@std/assert";
import { join } from "@std/path";
import { compilePattern } from "../src/compile.ts";
import { parseFieldLock } from "../src/field-lock.ts";

const fixture = new URL(
  "../../../row-patterns/samples/notice-items.ts",
  import.meta.url,
);
const lockFile = new URL("notice-items.lock.json", fixture);

test("rejects unbounded or ambiguous row expansion and callbacks that capture outer state", async () => {
  const source = await Deno.readTextFile(fixture);
  const lock = parseFieldLock(JSON.parse(await Deno.readTextFile(lockFile)));
  const folder = await Deno.makeTempDir();
  try {
    const path = join(folder, "notice-items.ts");
    for (
      const [text, next, message] of [
        [".slice(0, 32)", ".slice(0, 257)", "Bound the flatMap output"],
        [
          "row.expanded && row.told",
          "row.title && row.told",
          "Cannot lower BinaryExpression",
        ],
        [
          'subRowKey(row, "details")',
          'subRowKey(row, "summary")',
          "distinct nonempty emitted subkeys",
        ],
        ["  const items:", '  const outside = "outside";\n  const items:', ""],
        [
          "toSorted(compareRowKeys)",
          "toSorted(() => 0)",
          "Order a source relation",
        ],
      ]
    ) {
      let changed = source.replace(text, next);
      if (!message) {
        changed = changed.replace(
          "const label = row.title.trim();",
          "const label = outside;",
        );
      }
      assert(changed !== source);
      await Deno.writeTextFile(path, changed);
      const result = compilePattern(path, lock);
      assert(!result.ok);
      if (message) {
        assert(
          result.diagnostics[0].message.includes(message),
          JSON.stringify(result),
        );
      } else {assert(
          result.diagnostics[0].message.includes("Cannot lower Identifier"),
        );}
    }
  } finally {
    await Deno.remove(folder, { recursive: true });
  }
});
