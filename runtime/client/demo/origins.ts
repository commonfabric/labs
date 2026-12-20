/** Validates exact HTTP authorities for the loopback development shell. */

// Preserve the authority verbatim. URL parsing normalizes case, default
// ports, shortened IPv4 addresses and trailing slashes.
const pattern = /^https?:\/\/((\[[\da-fA-F:.]+\]|[a-zA-Z\d.-]+)(?::(\d+))?)$/;

/** Checks bracketed IPv6, dotted IPv4 and DNS labels like the row server. */
function validHost(host: string) {
  if (host.startsWith("[")) return URL.canParse("http://" + host);
  const name = host.replace(/\.$/, "");
  const labels = name.split(".");
  if (/^[\d.]+$/.test(name)) {
    return labels.length === 4 &&
      labels.every((part) =>
        /^(0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255
      );
  }
  return name.length <= 253 &&
    labels.every((label) =>
      /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label)
    );
}

/** Maps each exact origin to its original authority, including explicit ports. */
export function developmentOrigins(cli: string[], configured: unknown = []) {
  if (!Array.isArray(configured)) {
    throw new Error("Expected an array in `dev_origins`.");
  }
  const origins = new Map<string, string>();
  for (const origin of [...configured, ...cli]) {
    const match = typeof origin === "string" && pattern.exec(origin);
    if (!match || !validHost(match[2]) || Number(match[3] ?? 0) > 65535) {
      throw new Error(
        "Invalid development origin in `--dev-origin` or `dev_origins`. " +
          "Expected an HTTP or HTTPS origin with an optional port.",
      );
    }
    origins.set(origin, match[1]);
  }
  return origins;
}
