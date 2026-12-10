/** The local loopback compiled-row wire protocol used by authenticated tools. */

const cookiePattern =
  /^cf_row_session_[0-9]+(?:_[A-Za-z0-9_-]+)?=[a-f0-9]{64}$/;
const validSpace = /^[A-Za-z0-9_-]+$/;
const localHosts = new Set(["127.0.0.1", "localhost", "[::1]"]);

export async function rowEndpoint(
  apiUrl: string | undefined,
  space?: string,
): Promise<URL | undefined> {
  if (!apiUrl) return;
  let base: URL;
  try {
    base = new URL(apiUrl);
    if (
      base.protocol !== "http:" || !localHosts.has(base.hostname) ||
      base.username || base.password || base.search || base.hash
    ) return;
  } catch {
    return;
  }
  if (!base.pathname.endsWith("/")) base.pathname += "/";
  const fixedSpace = /^\/spaces\/([A-Za-z0-9_-]+)\/$/.exec(base.pathname)?.[1];
  if (fixedSpace && space && space !== fixedSpace) return;
  if (base.pathname !== "/" && !fixedSpace) return;
  const paths: URL[] = [];
  if (base.pathname === "/" && space && validSpace.test(space)) {
    paths.push(new URL(`spaces/${encodeURIComponent(space)}/`, base));
  }
  if (!space || space === "default" || base.pathname !== "/") paths.push(base);
  for (const path of paths) {
    const response = await fetch(new URL("api/protocol", path), {
      redirect: "error",
      signal: AbortSignal.timeout(1500),
    }).catch(() => undefined);
    if (!response) continue;
    if (
      response.ok &&
      response.headers.get("content-type")?.includes("application/json")
    ) {
      const object = await response.json().catch(() => undefined);
      if (object?.kind === "commonfabric-compiled-row") {
        if (object.version !== 1) {
          throw new Error("Unsupported compiled-row protocol version");
        }
        return path;
      }
    }
    await response.body?.cancel().catch(() => undefined);
  }
}

export class RowSession {
  #cookie: string;
  readonly base: URL;

  private constructor(base: URL, cookie: string) {
    this.base = base;
    this.#cookie = cookie;
  }

  static async open(
    base: URL,
    path?: string,
    write = false,
  ): Promise<RowSession> {
    if (write && !path) {
      throw new Error(
        "Compiled-row calls require a session file via --identity",
      );
    }
    if (path) {
      const info = await Deno.lstat(path).catch((error) => {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      });
      if (info) {
        if (!info.isFile || info.mode === null || (info.mode & 0o077) !== 0) {
          throw new Error(
            "Use a private compiled-row session file with mode 0600",
          );
        }
        const saved = JSON.parse(await Deno.readTextFile(path));
        if (saved?.base !== base.href || !cookiePattern.test(saved?.cookie)) {
          throw new Error(
            "The session file belongs to a different compiled-row endpoint",
          );
        }
        return new RowSession(base, saved.cookie);
      }
    }
    const response = await fetch(
      new URL(`api/session?role=${write ? "writer" : "reader"}`, base),
      { redirect: "error", signal: AbortSignal.timeout(5000) },
    );
    const cookie = response.headers.get("set-cookie")?.split(";")[0];
    await response.body?.cancel();
    if (!response.ok || !cookie || !cookiePattern.test(cookie)) {
      throw new Error("Could not open a compiled-row session");
    }
    if (path) {
      await Deno.writeTextFile(
        path,
        JSON.stringify({ base: base.href, cookie }),
        { createNew: true, mode: 0o600 },
      );
    }
    return new RowSession(base, cookie);
  }

  async request(path: string, body?: unknown) {
    const url = new URL(path, this.base);
    if (!url.href.startsWith(this.base.href)) {
      throw new Error("Invalid compiled-row route");
    }
    const response = await fetch(url, {
      redirect: "error",
      signal: AbortSignal.timeout(15000),
      headers: {
        Cookie: this.#cookie,
        ...(body !== undefined && { "Content-Type": "application/json" }),
      },
      ...(body !== undefined && { method: "POST", body: JSON.stringify(body) }),
    });
    const reply = await response.json();
    if (!response.ok || reply?.ok === false) {
      throw new Error(
        reply?.error?.message ??
          `Compiled-row request failed (${response.status})`,
      );
    }
    return reply;
  }

  async view(workload: string, instance?: string) {
    const query = new URLSearchParams({
      workload,
      ...(instance && { instance }),
    });
    return (await this.request(`api/view?${query}`)).view;
  }
}

/** Encodes workload IDs that cannot occupy a canonical reference slug. */
export function rowWorkloadSlug(workload: string): string {
  if (
    /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(workload) &&
    !workload.startsWith("row-id-")
  ) {
    return workload;
  }
  return "row-id-" + Array.from(
    new TextEncoder().encode(workload),
    (byte) => byte.toString(16).padStart(2, "0"),
  ).join("");
}

export function rowWorkloadId(slug: string): string {
  const encoded = /^row-id-((?:[a-f0-9]{2})+)$/.exec(slug)?.[1];
  if (!encoded) return slug;
  const bytes = Uint8Array.from(
    encoded.match(/../g) ?? [],
    (pair) => parseInt(pair, 16),
  );
  return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
}
