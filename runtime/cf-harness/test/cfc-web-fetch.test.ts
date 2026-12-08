import { expect } from "@std/expect";
import {
  CFC_ATOM_TYPE,
  CFC_CONCEPT_KIND,
  cfcAtom,
} from "@commonfabric/api/cfc";

import {
  webFetchCaveatLabel,
  webFetchPictureIngest,
  webFetchPictureTransport,
} from "../src/cfc-web-fetch.ts";
import { describe, it } from "@commonfabric/test-support/test";

/** Both prompt caveats, sourced to the web page at `origin`. */
const caveatsOf = (origin: string) => {
  const page = cfcAtom.resource("WebPage", origin);
  return [
    cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened, page),
    cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInfluence, page),
  ];
};

describe("cfc-web-fetch", () => {
  describe("webFetchCaveatLabel()", () => {
    it("returns both prompt caveats for the origin of each address, once per origin", () => {
      expect(webFetchCaveatLabel([
        "https://images.example/harbor.png",
        "https://cdn.images.example/a/harbor.png",
        "https://images.example/elsewhere",
      ])).toEqual({
        confidentiality: [
          ...caveatsOf("https://images.example"),
          ...caveatsOf("https://cdn.images.example"),
        ],
      });
    });

    it("tells origins apart by scheme and port as well as host", () => {
      const label = webFetchCaveatLabel([
        "http://images.example/",
        "https://images.example:8443/",
      ]);

      expect(label.confidentiality).toEqual([
        ...caveatsOf("http://images.example"),
        ...caveatsOf("https://images.example:8443"),
      ]);
      expect(label.confidentiality).not.toContainEqual(
        caveatsOf("https://images.example")[0],
      );
    });

    it("names an address with no HTTP origin as the opaque origin", () => {
      expect(webFetchCaveatLabel(["not a url", "ftp://files.example/"]))
        .toEqual({ confidentiality: caveatsOf("null") });
    });
  });

  describe("webFetchPictureIngest()", () => {
    it("returns a URL fetch's ExternalIngest for the picture, received when the bytes arrived, with no pinned source", () => {
      const atom = webFetchPictureIngest({
        type: "cf-harness.web-fetch-file",
        outputId: "run-1:web_fetch:1",
        url: "https://images.example/harbor.png",
        finalUrl: "https://cdn.images.example/a/harbor.png",
        status: 200,
        mediaType: "image/png",
        bytes: 10,
        digest: "sha256:0123",
        path: "/workspace/web-fetch/0123.png",
        fetchedAt: "2026-12-03T12:00:00.000Z",
      }, "2026-12-03T12:00:02.000Z");

      expect(atom).toEqual({
        type: CFC_ATOM_TYPE.ExternalIngest,
        kind: "url-fetch",
        url: "https://images.example/harbor.png",
        finalUrl: "https://cdn.images.example/a/harbor.png",
        receivedAt: "2026-12-03T12:00:02.000Z",
        valueDigest: "sha256:0123",
      });
      expect(Object.hasOwn(atom, "pinnedSource")).toBe(false);
    });
  });

  describe("webFetchPictureTransport()", () => {
    const picture = (finalUrl: string) => ({
      type: "cf-harness.web-fetch-file" as const,
      outputId: "run-1:web_fetch:1",
      url: "http://images.example/harbor.png",
      finalUrl,
      status: 200,
      mediaType: "image/png" as const,
      bytes: 10,
      digest: "sha256:0123",
      path: "/workspace/web-fetch/0123.png",
      fetchedAt: "2026-12-03T12:00:00.000Z",
    });

    it("returns the final address's host, port included, and whether it answered over TLS", () => {
      expect(
        webFetchPictureTransport(picture("https://cdn.example:8443/h.png")),
      ).toEqual({
        type: CFC_ATOM_TYPE.NetworkProvenance,
        host: "cdn.example:8443",
        tls: true,
      });
      expect(webFetchPictureTransport(picture("http://cdn.example/h.png")))
        .toEqual({
          type: CFC_ATOM_TYPE.NetworkProvenance,
          host: "cdn.example",
          tls: false,
        });
    });
  });
});
