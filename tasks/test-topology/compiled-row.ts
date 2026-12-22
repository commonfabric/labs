/**
 * Tests run by compiled-row-core.yml with Cargo, the native server and the
 * browser build available. The Deno-only lanes cannot prepare those inputs.
 */

const native = [
  "base/pattern-language/parity/parity.test.ts",
  "base/pattern-language/test/table-parity.test.ts",
  "base/pattern-language/test/harness/",
  "runtime/client/",
  "runtime/shell/test/row-assets.test.ts",
  "runtime/shell/test/row-auth-browser.test.ts",
  "runtime/shell/test/row-entry.test.ts",
  "runtime/shell/test/row-history-scrubber.test.ts",
  "runtime/shell/test/row-host-browser.test.ts",
  "runtime/shell/test/row-shell-browser.test.ts",
  "runtime/shell/test/row-shell-live.test.ts",
  "runtime/shell/test/row-space-view.test.ts",
  "runtime/harness-console/test/console.browser.test.ts",
  "runtime/state-inspector/row/",
  "runtime/fuse/row-mount/live.test.ts",
  "runtime/core/workloads/mail/main.test.ts",
  "runtime/core/workloads/tests/",
];

/** The native workflow runs Deno files, pattern modules and a Wasm driver. */
export function compiledRowTest(path: string) {
  if (path.startsWith("patterns/")) {
    return /\.test\.tsx?$/.test(path) ||
      /^patterns\/showcase\/iframe-[^/]*\/[^/]*\.test\.mts$/.test(path) ||
      path === "patterns/showcase/iframe-guests.test.mts";
  }
  return path === "runtime/core/wasm/collaborative.test.mjs" ||
    /(?:^|[/._])test\.[cm]?[jt]sx?$/.test(path) &&
      native.some((entry) =>
        entry.endsWith("/") ? path.startsWith(entry) : path === entry
      );
}
