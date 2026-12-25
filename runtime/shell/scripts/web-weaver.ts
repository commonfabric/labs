/** Loopback Web Weaver host for one operator-selected row deployment. */

import { newestBuild } from "@commonfabric/client";
import { parseAddressStrict } from "@commonfabric/client/address";

/** Accepts one canonical address on the configured deployment. */
function supported(url: URL, base: URL) {
  const address = url.searchParams.get("address");
  if (
    !address || url.searchParams.size !== 1 ||
    !address.startsWith("cf://" + base.host + "/")
  ) return false;
  try {
    return parseAddressStrict(address).space !== null;
  } catch {
    return false;
  }
}

/** Serves only the executable assets verified against the signed inventory. */
export async function webWeaver(base: URL, identity: string) {
  if (
    base.href !== base.origin + "/" ||
    !(base.protocol === "https:" ||
      (base.protocol === "http:" && base.hostname === "127.0.0.1"))
  ) throw new Error("Expected an HTTPS or loopback deployment origin");
  const build = await newestBuild(base, identity);
  const files = new Map(
    build.manifest.files.map((file) => [file.name, file.path]),
  );
  const entry = await Deno.readFile(
    new URL("../public/web-weaver.js", import.meta.url),
  );
  const html = `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Web Weaver</title><link rel="icon" href="data:,">
<style>
body { margin:0; font:1rem/1.5 system-ui; color:#183933; background:#fafbf8 }
header { display:flex; align-items:center; gap:.75rem; padding:1rem 5vw;
  font-weight:650; border-bottom:1px solid var(--shell-divider,#ddd) }
header svg { color:var(--shell-accent,#12685c) }
#sign-out { margin-inline-start:auto; padding:.45rem .85rem; font:inherit;
  font-weight:500; color:inherit; background:transparent; cursor:pointer;
  border:1px solid var(--shell-divider,#c7d6d1); border-radius:.6rem }
#sign-out:hover { background:var(--shell-highlight,#eef6f3) }
#sign-out:disabled { opacity:.6; cursor:default }
main, #status { max-width:62rem; margin-inline:auto; padding:2rem 5vw; overflow-wrap:anywhere }
main :where(h1,h2,h3) { margin-block:1.25rem .75rem }
main :where(p,details) { margin-block:.75rem }
main :where(cf-input) { display:block; margin-block:.6rem }
#pattern.invitation { max-width:34rem; padding-block:clamp(1rem,6vh,4rem) }
.invitation h1 { font-size:1.7rem; letter-spacing:-.035em }
.invitation .target { font-size:.85rem; color:var(--shell-text-muted,#526660) }
.invitation .terms { padding:1rem 1.25rem; margin:1.25rem 0; border-radius:1rem;
  background:var(--shell-highlight,#eef6f3); white-space:pre-wrap }
.invitation button { cursor:pointer; background:var(--shell-action,#12685c); color:white;
  border:0; border-radius:.6rem; padding:.7rem 1.25rem; font:inherit; font-weight:600 }
.invitation button:disabled { opacity:.6; cursor:default }
.invitation button + button { background:none; color:inherit }
#status:empty { display:none }
#status[role=alert] { color:var(--shell-danger,#953820) }
</style></head><body class="row-shell">
<header><svg aria-hidden="true" width="26" height="26" viewBox="0 0 26 26"
 fill="none" stroke="currentColor" stroke-width="4" stroke-linecap="round">
<path d="M8 3v8m0 6v6M18 3v5m0 6v9M3 14h10m0-3h10"/></svg>Web Weaver
<button type="button" id="sign-out" hidden>Sign out</button></header>
<p id="status" role="status">Opening space…</p>
<main id="pattern"></main>
<script type="module" src="/web-weaver.js" data-base="${base.origin}"
 data-identity="${identity}" data-main="${files.get("main.js")}"
 data-wasm="${files.get("commonfabric_core_wasm.wasm")}"
 data-worker="${files.get("worker.js")}"></script>
</body></html>`;
  return (request: Request) => {
    const url = new URL(request.url);
    if (url.pathname === "/web-weaver.js") {
      return new Response(entry, {
        headers: {
          "content-type": "text/javascript",
          "cache-control": "no-store",
        },
      });
    }
    if (
      url.pathname.startsWith("/assets/") && !url.pathname.endsWith(".html")
    ) {
      return build.serve(request);
    }
    const joining = url.pathname === "/join" ||
      url.pathname.startsWith("/join/");
    if (!joining && url.pathname !== "/space") {
      return new Response(null, { status: 404 });
    }
    // Only the top-level browser can scrub and validate the complete invitation.
    if (!joining && !supported(url, base)) {
      return new Response("Invalid or unsupported space link.", {
        status: 400,
      });
    }
    return new Response(html, {
      headers: {
        "content-type": "text/html;charset=utf-8",
        "content-security-policy":
          "frame-src 'none'; frame-ancestors 'none'; base-uri 'none'",
        "cache-control": "no-store",
        "referrer-policy": "no-referrer",
      },
    });
  };
}

if (import.meta.main) {
  const [origin, identity, port = "8787"] = Deno.args;
  if (!origin || !identity) {
    throw new Error("Expected deployment origin and server DID");
  }
  const handler = await webWeaver(new URL(origin), identity);
  Deno.serve({ hostname: "127.0.0.1", port: Number(port) }, handler);
}
