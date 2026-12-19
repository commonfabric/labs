#!/usr/bin/env -S deno run --allow-read

/** Suggests a compile check after the pattern maker edits a pattern. */

const rawInput = await new Response(Deno.stdin.readable).text();
let input: { tool_input?: { file_path?: string } } = {};

try {
  input = JSON.parse(rawInput);
} catch {
  Deno.exit(0);
}

const filePath = input.tool_input?.file_path || "";

if (
  filePath.includes("/patterns/") &&
  filePath.endsWith(".tsx") &&
  !filePath.endsWith(".test.tsx")
) {
  console.log(JSON.stringify({
    hookSpecificOutput: {
      hookEventName: "PostToolUse",
      additionalContext:
        "Edited pattern source " + JSON.stringify(filePath) + ". " +
        'Check the pattern entry with `deno task cf check "$space" "$entry" --first` for a new lineage. For an update, use `--revision N --lock FILE` in place of `--first`.',
    },
  }));
}

Deno.exit(0);
