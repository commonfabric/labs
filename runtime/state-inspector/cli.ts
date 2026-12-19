/** Prints an offline inspection of a checkpointed space. */

import {
  formatInspection,
  inspectCompiledRowSpace,
  isCompiledRowSpace,
} from "./mod.ts";

const USAGE =
  "inspect summary <db> [--json] [--address <address>] [--server-did <did>] [--publication-source <db>]";

/** Where the CLI writes its report and its diagnostics. */
export interface CliOutput {
  log(text: string): void;
  error(text: string): void;
}

/** Prints a report and returns the process exit code. */
export function main(argv: string[], output: CliOutput): number {
  const args: string[] = [];
  const flags = new Map<string, string>();
  let json = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") {
      output.log(USAGE);
      return 0;
    }
    if (arg === "--json") {
      json = true;
      continue;
    }
    if (!arg.startsWith("--")) {
      args.push(arg);
      continue;
    }
    const value = argv[++i];
    if (
      !["--address", "--server-did", "--publication-source"].includes(arg) ||
      !value || value.startsWith("--") || flags.has(arg)
    ) {
      output.error(USAGE);
      return 1;
    }
    flags.set(arg, value);
  }
  const [command, path] = args;
  if (args.length !== 2 || command !== "summary") {
    output.error(USAGE);
    return 1;
  }
  try {
    if (!isCompiledRowSpace(path)) {
      throw new Error("Expected a compiled-row backup");
    }
    output.log(
      formatInspection(
        inspectCompiledRowSpace(path, flags.get("--address"), undefined, {
          serverDid: flags.get("--server-did"),
          publicationSource: flags.get("--publication-source"),
        }),
        json,
      ),
    );
    return 0;
  } catch (error) {
    output.error(String(error));
    return 1;
  }
}
if (import.meta.main) Deno.exit(main(Deno.args, console));
