/** Builds the opaque frame's document and attributes before it is attached. */

import { encodeBase64 } from "@std/encoding/base64";

import { sha256 } from "@commonfabric/content-hash";
import type {
  GuestBytes,
  GuestGrant,
  GuestTheme,
} from "@commonfabric/pattern-language/guest";

import { GUEST_BASE_SHEET } from "../../../ui/src/v2/components/cf-theme/guest-base-sheet.ts";

/**
 * Installs a sheet before the guest's own rules and follows theme changes
 * on the SDK port. The source of this function runs inside the opaque frame.
 */
function installTheme(initial: GuestTheme) {
  const root = document.documentElement;
  const style = document.createElement("style");
  document.head.append(style);
  const sheet = style.sheet!;
  function apply(theme: GuestTheme) {
    if (sheet.cssRules.length) sheet.deleteRule(0);
    sheet.insertRule(":root {}");
    const rule = sheet.cssRules[0];
    if (!(rule instanceof CSSStyleRule)) return;
    for (const [name, value] of Object.entries(theme)) {
      if (name.startsWith("--cf-theme-")) rule.style.setProperty(name, value);
    }
    if (theme.colorScheme) {
      root.dataset.colorScheme = theme.colorScheme;
      rule.style.colorScheme = theme.colorScheme;
    }
    if (theme.density) root.dataset.density = theme.density;
  }
  apply(initial);
  globalThis.addEventListener("message", function attach(event) {
    if (
      event.source !== parent || event.data?.kind !== "guest-port" ||
      event.ports.length !== 1
    ) return;
    globalThis.removeEventListener("message", attach);
    event.ports[0].addEventListener("message", ({ data }) => {
      if ((data.kind === "init" || data.kind === "update") && data.theme) {
        apply(data.theme);
      }
    });
  });
}

/**
 * Removes the WebRTC interfaces, which open connections that `connect-src`
 * does not govern. The policy also states `webrtc 'block'`, for a browser that
 * enforces it. This is part of the guest's own script element because a frame
 * the guest nests admits that same script and gives it a new global object.
 *
 * A function the script declares exists before the script's first statement
 * runs, so these statements name no global a guest could replace that way. They
 * also go on after a name that strict code cannot delete, because it declares a
 * function of that name.
 */
const withholdWebRtc =
  "for(const name of({}).constructor.getOwnPropertyNames(this))" +
  "if(/^(?:webkit|moz)?RTC/.test(name))try{delete this[name]}catch{}";

/** Matches the space and comments between two directives. */
const gap = String
  .raw`(?:\s|//[^\n\r\u2028\u2029]*[\n\r\u2028\u2029]|/\*(?:[^*]|\*(?!/))*\*/)*`;

/** Matches one string, in which a backslash can precede any character. */
const text = String
  .raw`(?:"(?:[^"\\\n\r]|\\[^])*"|'(?:[^'\\\n\r]|\\[^])*')`;

/**
 * Matches a script whose leading directives include `use strict`. Each part
 * begins with a different character, so a failed match takes linear time.
 */
const strictScript = new RegExp(
  String.raw`^${gap}(?:${text}${gap}(?:;${gap})?)*?` +
    `(?:"use strict"|'use strict')`,
);

/** Puts `first` ahead of a script and keeps the script's strict mode. */
function runFirst(first: string, script: string) {
  // An interpreter line is a comment only at the very start.
  const body = script.replace(/^#!.*/, "");
  return (strictScript.test(body) ? '"use strict";' : "") + first + body;
}

/** Checks the bytes returned for one PLAN-104 file before decoding or caching. */
export function verifyGuestFile(
  file: GuestBytes,
  expected: { hash: string; size: number },
) {
  if (
    file.bytes.length !== expected.size ||
    sha256(file.bytes).toHex() !== expected.hash
  ) {
    throw new Error("Guest file does not match the plan");
  }
  return file;
}

/** Builds a version 1 frame from verified bundle contents (CLIENT-74). */
export function buildGuestDocument(options: {
  document: string;
  theme?: GuestTheme;
  script: string;
  assets?: ReadonlyMap<string, GuestBytes>;
  grants?: readonly GuestGrant[];
  version?: number;
}) {
  if ((options.version ?? 1) !== 1) {
    throw new Error("Unsupported guest version");
  }
  const grants = new Set(options.grants);
  for (const grant of grants) {
    if (
      grant !== "pointer-lock" && grant !== "gamepad" && grant !== "autoplay"
    ) {
      throw new TypeError("Unknown guest grant");
    }
  }
  const sandbox = grants.has("pointer-lock")
    ? "allow-scripts allow-pointer-lock"
    : "allow-scripts";
  const allow = (["gamepad", "autoplay"] as const).filter((name) =>
    grants.has(name)
  )
    .map((name) => name + " *").join("; ");

  // Hash exactly the text the HTML tokenizer sees. Escape end tags in
  // bundled string literals and keep the policy ahead of all guest markup.
  const script = runFirst(
    withholdWebRtc,
    options.script.replace(/\r\n?/g, "\n").replace(
      /<\/script/gi,
      (match) => "<\\/" + match.slice(2),
    ),
  );
  if (/\0|<!--/u.test(script)) throw new Error("Unsafe inline guest script");
  const hash = (source: string) =>
    encodeBase64(sha256(new TextEncoder().encode(source)));
  const initial = JSON.stringify(options.theme ?? {}).replaceAll(
    "<",
    "\\u003c",
  );
  const setup = `(${installTheme.toString()})(${initial})`;
  const presentation =
    `<style>${GUEST_BASE_SHEET}</style><script>${setup}</script>`;
  const scripts = [script, setup].map((source) => `'sha256-${hash(source)}'`);
  const csp = [
    "default-src 'none'",
    `script-src ${scripts.join(" ")} 'wasm-unsafe-eval'`,
    "style-src 'unsafe-inline'",
    "worker-src blob:",
    "img-src data: blob:",
    "font-src data: blob:",
    "media-src data: blob:",
    "connect-src 'none'",
    "frame-src 'none'",
    "form-action 'none'",
    "webrtc 'block'",
  ].join("; ");
  const html = options.document.replace(/^\s*<!doctype\s+html\s*>/i, "")
    .replace(/cf-asset:([^\s"'<>()[\]{}#?]+)/g, (_, path: string) => {
      const asset = options.assets?.get(decodeURIComponent(path));
      if (!asset || !/^[\w.+-]+\/[\w.+-]+$/.test(asset.type)) {
        throw new TypeError("Missing or invalid guest asset");
      }
      return `data:${asset.type};base64,${encodeBase64(asset.bytes)}`;
    });
  const policy = `<meta http-equiv="Content-Security-Policy" content="${csp}">`;
  const srcdoc =
    `<!doctype html>${policy}${presentation}${html}<script>${script}</script>`;
  return { srcdoc, csp, sandbox, allow };
}

/** Immutable file description from the guest node in the verified plan. */
export type GuestFile = {
  specifier: string;
  hash: string;
  size: number;
  type: string;
};

/**
 * Shares concurrent file reads across mounts for the lifetime of one plan.
 * The session supplies the authenticated transport and discards this loader
 * when it drops the plan. Each failed read can be retried on the next mount.
 */
export function createGuestDocumentLoader(
  planHash: string,
  read: (
    planHash: string,
    specifier: string,
  ) => Promise<Uint8Array<ArrayBuffer>>,
) {
  const cache = new Map<string, Promise<GuestBytes>>();
  function load(file: GuestFile) {
    const key = JSON.stringify([
      file.specifier,
      file.hash,
      file.size,
      file.type,
    ]);
    let pending = cache.get(key);
    if (!pending) {
      pending = read(planHash, file.specifier).then((bytes) =>
        verifyGuestFile({ bytes: bytes.slice(), type: file.type }, file)
      ).catch((error) => {
        cache.delete(key);
        throw error;
      });
      cache.set(key, pending);
    }
    return pending;
  }

  return async (node: {
    version: number;
    document: GuestFile;
    script: GuestFile;
    assets?: ReadonlyMap<string, GuestFile>;
    grants?: readonly GuestGrant[];
  }, theme?: () => GuestTheme | undefined) => {
    if (node.version !== 1) throw new Error("Unsupported guest version");
    const [document, script, entries] = await Promise.all([
      load(node.document),
      load(node.script),
      Promise.all(
        Array.from(
          node.assets ?? [],
          async ([path, spec]) => [path, await load(spec)] as const,
        ),
      ),
    ]);
    const assets = new Map(entries);
    const decoder = new TextDecoder("utf-8", { fatal: true });
    return {
      ...buildGuestDocument({
        version: node.version,
        theme: theme?.(),
        grants: node.grants,
        assets,
        document: decoder.decode(document.bytes),
        script: decoder.decode(script.bytes),
      }),
      assets,
    };
  };
}
