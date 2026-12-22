import * as path from "@std/path";

/**
 * Whether Playwright finished unpacking the browser whose executable is
 * `executable`. Playwright marks an unpacked browser complete at the root of
 * its revision's directory, which holds the executable.
 */
export function browserInstalled(executable: string): boolean {
  let directory = path.dirname(executable);
  for (;;) {
    try {
      Deno.statSync(path.join(directory, "INSTALLATION_COMPLETE"));
      return true;
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
    const parent = path.dirname(directory);
    if (parent === directory) return false;
    directory = parent;
  }
}
