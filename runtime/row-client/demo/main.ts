/** Selects the filled shell or the native-only survey fixture entry. */

if (typeof document === "undefined") {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Static fixtures serve one module for both the page and its worker.
  await import("../src/worker/core-worker.ts");
} else if (document.getElementById("boot")) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- The filled shell runs only in the document realm.
  await import("../src/boot/browser.ts");
} else {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Only a directly served static fixture opens a native socket.
  await import("./native.ts");
}
