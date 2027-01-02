import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { directoryEndpoint } from "../host/transport.ts";
import { descriptionStatement, SigningKey } from "../identity/mod.ts";
import { type Bytes, joseToBeSigned, jws } from "../protocol/mod.ts";
import { assetPath, buildManifest, loadBuild } from "./manifest.ts";
import {
  deploymentDescription,
  DeploymentUnavailable,
  newestBuild,
} from "./reload.ts";

const origin = new URL("https://server.invalid/");
const encoder = new TextEncoder();

function build() {
  const files = {
    "map.js": encoder.encode("export const lazy = true"),
    "worker.js": encoder.encode("postMessage(1)"),
    "main.js": encoder.encode("export {}"),
    "index.html": encoder.encode("<main>✓</main>"),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  };
  const manifest = buildManifest(files);
  const bytes = encoder.encode(JSON.stringify(manifest));
  const path = assetPath("build-manifest.json", sha256(bytes).toHex());
  const data = new Map<string, Bytes>([[path, bytes], [
    "/build-manifest.json",
    bytes,
  ]]);
  for (const file of manifest.files) data.set(file.path, files[file.name]);
  const request: typeof fetch = (input) => {
    const url = new URL(
      input instanceof Request ? input.url : input.toString(),
    );
    expect(url.origin).toBe(origin.origin);
    const body = data.get(url.pathname);
    return Promise.resolve(new Response(body, { status: body ? 200 : 404 }));
  };
  return { manifest, files, data, path, request };
}

describe("manifest", () => {
  it("serves the complete verified build on a second origin after deployment removal", async () => {
    const { manifest, files, data, path, request } = build();
    expect(manifest.files.map((f) => f.name)).toEqual(
      Object.keys(files).sort(),
    );
    expect(manifest.formats).toEqual([1]);
    expect(manifest.profiles).toEqual([
      "daf07afa2a354e67bfcdc648703a7c000d24e0a5acef4da99a783cc0ab9e49ef",
    ]);
    const host = await loadBuild(new URL(path, origin), request);
    data.clear();
    const get = (path: string) =>
      host.serve(new Request("https://embed.invalid" + path));
    expect(await get(path).json()).toEqual(manifest);
    expect(await get("/build-manifest.json").json()).toEqual(manifest);
    expect(get("/").headers.get("cache-control")).toBe("no-cache");
    expect(get("/").headers.get("vary")).toBe("*");
    expect(new Uint8Array(await get("/").arrayBuffer())).toEqual(
      files["index.html"],
    );
    for (const file of manifest.files) {
      const res = get(file.path);
      expect(res.headers.get("content-type")).toBe(file.contentType);
      expect(res.headers.get("cache-control")).toContain("immutable");
      const bytes = new Uint8Array(await res.arrayBuffer());
      expect(bytes.length).toBe(file.length);
      expect(sha256(bytes).toHex()).toBe(file.sha256);
      expect(bytes).toEqual(files[file.name]);
    }
    expect(get("/server.json").status).toBe(404);
  });

  it("rejects a missing, truncated or substituted resource before publishing", async () => {
    for (const kind of ["missing", "truncated", "substituted"]) {
      const { manifest, path, data, request } = build();
      const file = manifest.files.at(-1)!;
      if (kind === "missing") {
        data.delete(file.path);
      } else {
        data.set(
          file.path,
          new Uint8Array(file.length - Number(kind === "truncated")),
        );
      }
      await expect(loadBuild(new URL(path, origin), request)).rejects.toThrow();
    }
  });

  it("rejects incorrect lengths, duplicate names, foreign paths and a changed manifest", async () => {
    for (const kind of ["length", "duplicate", "path", "digest"]) {
      const { manifest, path, data, request } = build();
      const file = manifest.files[0];
      if (kind === "length") file.length++;
      if (kind === "duplicate") manifest.files[1] = file;
      if (kind === "path") file.path = "//foreign.invalid/file";
      if (kind === "digest") manifest.identifier = "changed";
      const target = kind === "digest" ? path : "/build-manifest.json";
      data.set(target, encoder.encode(JSON.stringify(manifest)));
      await expect(loadBuild(new URL(target, origin), request)).rejects
        .toThrow();
    }
  });

  it("marks only failed description transfers as retryable", async () => {
    const respond = (status: number) => () =>
      Promise.resolve(new Response(null, { status }));
    const interrupted = () =>
      Promise.resolve(
        new Response(
          new ReadableStream({
            start(controller) {
              controller.error(new TypeError("Interrupted"));
            },
          }),
        ),
      );
    const offline = () => Promise.reject(new TypeError("offline"));
    const malformed = () => Promise.resolve(new Response("!"));
    for (const request of [respond(503), respond(429), offline, interrupted]) {
      await expect(newestBuild(origin, undefined, request)).rejects.toThrow(
        DeploymentUnavailable,
      );
    }
    for (const code of [403, 404]) {
      const failure = newestBuild(origin, undefined, respond(code));
      await expect(failure).rejects.toThrow("HTTP " + code);
      await expect(failure).rejects.not.toThrow(DeploymentUnavailable);
    }
    await expect(newestBuild(origin, undefined, malformed)).rejects.toThrow(
      SyntaxError,
    );
  });

  it("refreshes expired descriptions while keeping the verified identity", async () => {
    const signed = (key: SigningKey, socket: string) => {
      const description = {
        identity: key.did,
        requires: ["base"],
        socket,
        validFor: 60_000,
      };
      const signature = key.sign(
        joseToBeSigned(descriptionStatement(origin.host, description)),
      );
      return JSON.stringify({
        ...description,
        ...jws(signature, key.publicKey),
      });
    };
    const key = new SigningKey();
    const initial = {
      origin: origin.origin,
      received: performance.now() - 60_000,
      date: Date.now() - 60_000,
      body: signed(key, "/expired"),
    };
    const refresh = (signer: SigningKey) =>
      deploymentDescription(
        origin,
        undefined,
        () => Promise.resolve(new Response(signed(signer, "/current"))),
        initial,
      );
    expect((await refresh(key)).description.socket).toBe("/current");
    await expect(refresh(new SigningKey())).rejects.toThrow("signature");
  });

  it("takes the first signed manifest and verifies the pinned deployment", async () => {
    const { path, request, data } = build();
    const key = new SigningKey();
    const description = {
      builds: [{ manifest: path }, { manifest: "/missing" }],
      identity: key.did,
      requires: ["base"],
      socket: "/socket",
      validFor: 60_000,
    };
    const signature = key.sign(
      joseToBeSigned(descriptionStatement(origin.host, description)),
    );
    const publish = () =>
      data.set(
        "/.well-known/cf-server",
        encoder.encode(JSON.stringify({
          ...description,
          ...jws(signature, key.publicKey),
        })),
      );
    publish();
    // Startup must succeed without requesting any lazy module.
    data.delete(assetPath("map.js", sha256(build().files["map.js"]).toHex()));
    const host = await newestBuild(origin, key.did, request, "startup");
    expect(host.manifest).toEqual(build().manifest);
    const signed = host.signedDescription;
    const endpoint = await directoryEndpoint(origin, key.did, signed);
    expect(endpoint.socket.href).toBe("wss://server.invalid/socket");
    expect(endpoint.received).toBe(signed.received);
    await expect(directoryEndpoint(origin, new SigningKey().did, signed))
      .rejects.toThrow("signature");
    await expect(
      directoryEndpoint(new URL("http://server.invalid/"), key.did, signed),
    )
      .rejects.toThrow("origin");
    await expect(directoryEndpoint(origin, key.did, {
      ...signed,
      body: signed.body.replace("/socket", "/different"),
    })).rejects.toThrow("signature");
    await expect(newestBuild(origin, new SigningKey().did, request)).rejects
      .toThrow("signature");
    description.builds.reverse();
    publish();
    await expect(newestBuild(origin, key.did, request)).rejects.toThrow(
      "signature",
    );
  });

  it("reports update-required for the features it lacks when it cannot read the signature", async () => {
    const key = new SigningKey();
    const description = (requires: unknown) => ({
      identity: key.did,
      requires,
      socket: "/socket",
      validFor: 60_000,
    });
    const endpoint = (body: object) =>
      directoryEndpoint(origin, key.did, {
        origin: origin.origin,
        received: performance.now(),
        date: Date.now(),
        body: JSON.stringify(body),
      });
    // A signature in a form this client cannot decode, as a deployment that
    // requires a later feature may send.
    const unreadable = (requires: unknown) =>
      endpoint({
        ...description(requires),
        protected: "later",
        signature: "not hex",
      });
    await expect(unreadable(["base", "later", "d52-compact", "newer"])).rejects
      .toThrow(new Error("update-required later, newer"));
    await expect(unreadable(["base", "d52-compact"])).rejects.toThrow(
      new Error("Invalid server description signature"),
    );
    for (const requires of [undefined, "base", [1]]) {
      await expect(unreadable(requires)).rejects.toThrow(
        "Invalid description requirements",
      );
    }
    // A verified description that requires a later feature is still used,
    // so that an engine client can load the build it lists.
    const later = description(["base", "later"]);
    const signature = key.sign(
      joseToBeSigned(descriptionStatement(origin.host, later)),
    );
    const verified = await endpoint({
      ...later,
      ...jws(signature, key.publicKey),
    });
    expect(verified.socket.href).toBe("wss://server.invalid/socket");
  });

  it("takes default roots from the signed description and accepts lineage-only deployments", async () => {
    const key = new SigningKey();
    const endpoint = (listing: unknown) => {
      const description = {
        identity: key.did,
        requires: ["base"],
        socket: "/socket",
        validFor: 60_000,
        system_patterns: listing,
      };
      const signature = key.sign(
        joseToBeSigned(descriptionStatement(origin.host, description)),
      );
      return directoryEndpoint(origin, key.did, {
        origin: origin.origin,
        received: performance.now(),
        date: Date.now(),
        body: JSON.stringify({
          ...description,
          ...jws(signature, key.publicKey),
        }),
      });
    };
    const home = "11".repeat(32), profile = "22".repeat(32);
    const source = { space: new SigningKey().did, publisher: key.did };
    const declared = {
      home: {
        source,
        lineage: home,
        inputs: { resident: "creator", card: { constant: profile } },
      },
      profile: { source, lineage: profile, inputs: {} },
    };
    const current = await endpoint({ default_roots: declared });
    expect(current.homeRoot).toBe(home);
    expect(current.profileRoot).toBe(profile);
    expect(current.defaultRoots).toEqual({ home: source, profile: source });
    await expect(endpoint({
      default_roots: {
        ...declared,
        home: {
          ...declared.home,
          source: { ...source, space: "invalid" },
        },
      },
    })).rejects.toThrow("Invalid default root");
    const previous = await endpoint({ home_root: home, profile_root: profile });
    expect(previous.homeRoot).toBe(home);
    expect(previous.profileRoot).toBe(profile);
    expect(previous.defaultRoots).toBeUndefined();
    await expect(
      endpoint({ home_root: home, default_roots: { home: declared.home } }),
    )
      .rejects.toThrow("Invalid default root");
  });

  it("allows signed cross-origin sockets while preventing HTTPS downgrades and tampering", async () => {
    const key = new SigningKey();
    const makeSigned = (pageOrigin: URL, socket: string) => {
      const description = {
        identity: key.did,
        requires: ["base"],
        socket,
        validFor: 60_000,
      };
      const signature = key.sign(
        joseToBeSigned(descriptionStatement(pageOrigin.host, description)),
      );
      return {
        origin: pageOrigin.origin,
        received: performance.now(),
        date: Date.now(),
        body: JSON.stringify({
          ...description,
          ...jws(signature, key.publicKey),
        }),
      };
    };

    // Signed cross-origin wss:// and https:// sockets are accepted from https://.
    const wssSigned = makeSigned(
      origin,
      "wss://ws.server.invalid/api/storage/memory",
    );
    const wssEndpoint = await directoryEndpoint(origin, key.did, wssSigned);
    expect(wssEndpoint.socket.href).toBe(
      "wss://ws.server.invalid/api/storage/memory",
    );

    // Unpinned https:// origin allows a subdomain socket, but rejects an
    // unrelated third-party host; pinning the deployment identity allows it.
    const unpinnedSubdomain = await directoryEndpoint(
      origin,
      undefined,
      wssSigned,
    );
    expect(unpinnedSubdomain.socket.href).toBe(
      "wss://ws.server.invalid/api/storage/memory",
    );
    const unrelatedSigned = makeSigned(
      origin,
      "wss://other.invalid/api/storage/memory",
    );
    await expect(
      directoryEndpoint(origin, undefined, unrelatedSigned),
    ).rejects.toThrow("Unexpected deployment socket");
    const pinnedUnrelated = await directoryEndpoint(
      origin,
      key.did,
      unrelatedSigned,
    );
    expect(pinnedUnrelated.socket.href).toBe(
      "wss://other.invalid/api/storage/memory",
    );

    const httpsSigned = makeSigned(
      origin,
      "https://ws.server.invalid/api/storage/memory",
    );
    const httpsEndpoint = await directoryEndpoint(origin, key.did, httpsSigned);
    expect(httpsEndpoint.socket.href).toBe(
      "wss://ws.server.invalid/api/storage/memory",
    );

    // Tampered cross-origin signed body is rejected.
    await expect(
      directoryEndpoint(origin, key.did, {
        ...wssSigned,
        body: wssSigned.body.replace(
          "ws.server.invalid",
          "evil.server.invalid",
        ),
      }),
    ).rejects.toThrow("signature");

    // Insecure downgrades (ws:// and http://) from https:// are rejected.
    for (
      const bad of [
        "ws://ws.server.invalid/api/storage/memory",
        "http://ws.server.invalid/api/storage/memory",
        "wss://user:pass@ws.server.invalid/api/storage/memory",
        "wss://ws.server.invalid/api/storage/memory?token=1",
        "wss://ws.server.invalid/api/storage/memory#frag",
        "ftp://ws.server.invalid/api/storage/memory",
      ]
    ) {
      await expect(
        directoryEndpoint(origin, key.did, makeSigned(origin, bad)),
      ).rejects.toThrow("Unexpected deployment socket");
    }

    // http:// origin allows ws://, wss://, http:// (-> ws://), and https:// (-> wss://).
    const httpOrigin = new URL("http://server.invalid/");
    for (
      const [input, expected] of [
        [
          "ws://ws.server.invalid/api/storage/memory",
          "ws://ws.server.invalid/api/storage/memory",
        ],
        [
          "wss://ws.server.invalid/api/storage/memory",
          "wss://ws.server.invalid/api/storage/memory",
        ],
        [
          "http://ws.server.invalid/api/storage/memory",
          "ws://ws.server.invalid/api/storage/memory",
        ],
        [
          "https://ws.server.invalid/api/storage/memory",
          "wss://ws.server.invalid/api/storage/memory",
        ],
      ] as const
    ) {
      const endpoint = await directoryEndpoint(
        httpOrigin,
        key.did,
        makeSigned(httpOrigin, input),
      );
      expect(endpoint.socket.href).toBe(expected);
    }
  });
});
