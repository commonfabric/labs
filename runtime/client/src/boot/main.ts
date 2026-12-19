/** A signed update can start on a prefilled page or a static survey page. */

if (document.getElementById("boot")) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Adopt the prefilled page and its socket.
  await import("./prefilled.ts");
} else {
  // deno-lint-ignore cf-imports/no-inline-module-import -- The static survey opens its own session.
  await import("../../demo/native.ts");
}
