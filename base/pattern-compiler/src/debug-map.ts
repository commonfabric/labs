/** Computes identities for the optional operator source map. */

const utf8 = new TextEncoder();

function keyOrder(left: string, right: string): number {
  const a = utf8.encode(left);
  const b = utf8.encode(right);
  for (let index = 0; index < Math.min(a.length, b.length); index++) {
    if (a[index] !== b[index]) return a[index] - b[index];
  }
  return a.length - b.length;
}

function canonical(value: unknown): string {
  if (Array.isArray(value)) return "[" + value.map(canonical).join(",") + "]";
  if (value !== null && typeof value === "object") {
    return "{" + Object.entries(value).sort(([a], [b]) => keyOrder(a, b))
      .map(([key, value]) => JSON.stringify(key) + ":" + canonical(value))
      .join(",") +
      "}";
  }
  return JSON.stringify(value);
}

export async function debugDigest(value: unknown): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    utf8.encode(canonical(JSON.parse(JSON.stringify(value)))),
  );
  return Array.from(
    new Uint8Array(digest),
    (byte) => byte.toString(16).padStart(2, "0"),
  ).join("");
}
