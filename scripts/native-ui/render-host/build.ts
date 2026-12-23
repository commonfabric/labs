/** Packages the matching renderer and components into an offline document. */

import { sha256 } from "@commonfabric/content-hash";

const result = await new Deno.Command("deno", {
  args: [
    "bundle",
    "--frozen",
    "--minify",
    "--sourcemap=inline",
    "--platform=browser",
    "scripts/native-ui/render-host/main.ts",
  ],
}).output();
if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
const source = new TextDecoder().decode(result.stdout);
const marker = "//# sourceMappingURL=data:application/json;base64,";
const at = source.lastIndexOf(marker);
if (at < 0) throw new Error("Missing renderer source map");
const { sources } = JSON.parse(atob(source.slice(at + marker.length).trim()));
for (const path of sources) {
  if (
    /client\/src\/(worker|driver|host\/(transport|row-client-host|pending-events))\b|core\/wasm\//
      .test(path)
  ) {
    throw new Error("Session dependency in render host: " + path);
  }
}
const encoder = new TextEncoder();
// A literal opening tag after an HTML comment marker also changes the
// tokenizer state, making it skip the closing tag of the enclosing script.
const js = source.slice(0, at).replace(
  /<\/?script/gi,
  (tag) => "\\x3c" + tag.slice(1),
);
const hash = sha256(encoder.encode(js)).toBase64();
const page = `<!doctype html>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-${hash}'; style-src 'unsafe-inline'; img-src blob: data:; media-src blob: data:; font-src data:; base-uri 'none'; form-action 'none'; connect-src 'none'; frame-src 'self'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
:root{color-scheme:light dark;font:16px system-ui}body{margin:0}
</style>
<main></main>
<script type="module">${js}</script>`;
const out = Deno.args[0];
const bytes = encoder.encode(page);
await Deno.writeFile(out + "/render.html", bytes);
await Deno.writeTextFile(out + "/render.sha256", sha256(bytes).toHex() + "\n");
