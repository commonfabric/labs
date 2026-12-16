/**
 * Builds the console from the committed protocol and the page sources.
 * Cargo embeds the outputs verbatim, including on machines without Deno.
 */

type Schema = {
  $ref?: string;
  type?: string | string[];
  const?: string | boolean;
  enum?: string[];
  properties?: Record<string, Schema>;
  required?: string[];
  additionalProperties?: Schema | boolean;
  items?: Schema;
  oneOf?: Schema[];
  anyOf?: Schema[];
};

type Index = {
  bundle: string;
  methods: { name: string; params: string; result: string }[];
};

/** Runs the repository's Deno version in the package directory. */
async function deno(args: string[], input?: string) {
  const child = new Deno.Command(Deno.execPath(), {
    args,
    cwd: import.meta.dirname,
    stdin: "piped",
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  const writer = child.stdin.getWriter();
  if (input) await writer.write(new TextEncoder().encode(input));
  await writer.close();
  const result = await child.output();
  if (!result.success) throw new Error("Console build failed.");
  return new TextDecoder().decode(result.stdout);
}

/**
 * Emits the shapes reachable from the method table and the server frames.
 * Schemars puts fields shared by all variants beside the union, so they
 * intersect it. The method table pairs each request with its own result.
 */
export async function types(): Promise<string> {
  const root = new URL("../core/harness/records/schemas/", import.meta.url);
  const index: Index = JSON.parse(
    await Deno.readTextFile(new URL("index.json", root)),
  );
  const { $defs }: { $defs: Record<string, Schema> } = JSON.parse(
    await Deno.readTextFile(new URL(index.bundle, root)),
  );
  const names = new Set(["EventFrame", "NoticeFrame", "Response"]);
  const methods = index.methods.map(({ name, params, result }) => {
    names.add(params);
    names.add(result);
    return `${JSON.stringify(name)}: {params: ${params}; result: ${result}}`;
  });
  function shape(schema: Schema): string {
    if (schema.$ref) {
      const name = schema.$ref.replace(/^#\/\$defs\//, "");
      names.add(name);
      return name;
    }
    if ("const" in schema) return JSON.stringify(schema.const);
    if (schema.enum) {
      return schema.enum.map((v) => JSON.stringify(v)).join(" | ");
    }
    const variants = schema.oneOf ?? schema.anyOf;
    const union = variants?.map(shape).join(" | ");
    if (schema.properties) {
      const fields = Object.entries(schema.properties).map(([key, value]) => {
        const optional = schema.required?.includes(key) ? "" : "?";
        return `${JSON.stringify(key)}${optional}: ${shape(value)}`;
      });
      const common = `{ ${fields.join("; ")} }`;
      return union ? `${common} & (${union})` : common;
    }
    if (union) return union;
    if (Array.isArray(schema.type)) {
      return schema.type.map((type) => shape({ ...schema, type })).join(" | ");
    }
    switch (schema.type) {
      case "integer":
        return "number";
      case "array":
        return `Array<${shape(schema.items ?? {})}>`;
      case "object": {
        const values = schema.additionalProperties;
        return `Record<string, ${
          typeof values === "object" ? shape(values) : "unknown"
        }>`;
      }
      case "string":
      case "number":
      case "boolean":
      case "null":
        return schema.type;
      case undefined:
        return "unknown";
      default:
        throw new Error("Unknown protocol schema type.");
    }
  }
  const lines = [
    "/** Generated from harness-records.schema.json and index.json by deno task build. */",
    `export type Methods = { ${methods.join("; ")} };`,
  ];
  for (const name of names) {
    lines.push(`export type ${name} = ${shape($defs[name])};`);
  }
  return deno(["fmt", "--ext=ts", "-"], lines.join("\n\n"));
}

/** Bundles only local modules for the browser. */
export async function bundle(): Promise<string> {
  const js = await deno([
    "bundle",
    "--quiet",
    "--no-config",
    "--no-remote",
    "--no-npm",
    "--platform=browser",
    "src/page.ts",
  ]);
  return deno(["fmt", "--ext=js", "-"], js);
}

if (import.meta.main) {
  await Deno.mkdir("generated", { recursive: true });
  await Deno.writeTextFile("generated/protocol.ts", await types());
  await Deno.writeTextFile("generated/console.js", await bundle());
}
