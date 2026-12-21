/** Where Playwright keeps the browsers it installs. */

/**
 * Whether Playwright has finished installing a browser whose directory
 * starts with `name`, in its platform's cache or in
 * `PLAYWRIGHT_BROWSERS_PATH`.
 */
export function playwrightInstalled(name: string) {
  // Playwright's own choice of cache for each platform, which an empty
  // variable leaves as it is. Browsers kept in the package itself, `0`, are
  // left to the launch to report.
  const configured = Deno.env.get("PLAYWRIGHT_BROWSERS_PATH") || undefined;
  if (configured === "0") return true;
  const home = Deno.env.get("HOME") ?? "";
  const cache = configured ??
    (Deno.build.os === "darwin"
      ? home + "/Library/Caches/ms-playwright"
      : Deno.build.os === "windows"
      ? (Deno.env.get("LOCALAPPDATA") || "") + "/ms-playwright"
      : (Deno.env.get("XDG_CACHE_HOME") || home + "/.cache") +
        "/ms-playwright");
  try {
    return [...Deno.readDirSync(cache)].some((entry) =>
      entry.isDirectory && entry.name.startsWith(name + "-") &&
      [...Deno.readDirSync(cache + "/" + entry.name)].some((file) =>
        file.name === "INSTALLATION_COMPLETE"
      )
    );
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
}
