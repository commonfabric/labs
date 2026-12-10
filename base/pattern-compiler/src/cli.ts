import { compilePattern } from "./compile.ts";

const [source, ...extra] = Deno.args;
if (!source || extra.length) {
  console.error("Usage: deno task compile SOURCE.ts");
  Deno.exit(2);
}
const result = compilePattern(source);
if (!result.ok) {
  for (const diagnostic of result.diagnostics) {
    console.error(
      `${diagnostic.file}:${diagnostic.line}:${diagnostic.column} ${diagnostic.code} ${diagnostic.message}`,
    );
  }
  Deno.exit(1);
}
console.log(JSON.stringify(result.plan, null, 2));
