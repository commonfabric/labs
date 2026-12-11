import { Database } from "@db/sqlite";
import { fromFileUrl } from "@std/path";

const native = new URL(
  "../core/target/debug/commonfabric-row-server",
  import.meta.url,
);

/** Detects a compiled row store without running migration or opening it for writes. */
export function isCompiledRowStore(path: string): boolean {
  try {
    if (!Deno.statSync(path).isFile) return false;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
  const db = new Database(path, { readonly: true });
  try {
    const statement = db.prepare(
      "SELECT count(*) AS present FROM sqlite_master WHERE type='table' AND name IN ('spaces','rows','event_batches','receipts','sessions')",
    );
    try {
      const row = statement.get<{ present: number }>();
      return row?.present === 5;
    } finally {
      statement.finalize();
    }
  } finally {
    db.close();
  }
}

export function compiledRowSummary(path: string): unknown {
  const output = new Deno.Command(fromFileUrl(native), {
    args: ["--inspect-store", path],
    stdout: "piped",
    stderr: "piped",
  }).outputSync();
  const decoder = new TextDecoder();
  if (!output.success) {
    throw new Error(decoder.decode(output.stderr).trim());
  }
  return JSON.parse(decoder.decode(output.stdout));
}
