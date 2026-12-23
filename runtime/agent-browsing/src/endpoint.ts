/** TOOL-40 projection for an isolated, owner-private model session. */
import { decodeBase64 } from "@std/encoding/base64";
import { encodeHex } from "@std/encoding/hex";

import { sha256 } from "@commonfabric/content-hash";

import type { Observation } from "./roles.ts";
import type { Descriptor } from "./tools/types.ts";

/** No retry window. Even a question can cause external page loads. */
export function catalog(tools: Descriptor[]) {
  return tools.map((
    { toolId, title, description, inputSchema, effectClass },
  ) => ({
    name: toolId,
    title,
    description,
    input_schema: inputSchema,
    effect: effectClass === "read" && toolId !== "page" ? "read" : "external",
    ...(toolId === "browser"
      ? {
        references: ["/urlHandle", "/valueHandle"].map((pointer) => ({
          pointer,
          kind: "held-value",
        })),
      }
      : {}),
    concurrent: false,
    runs_in: "service",
    label: { confidentiality: [], integrity: [] },
  }));
}

/**
 * The private browsing label stays on the job side. The Rust endpoint can
 * return the view only to the corresponding isolated owner session.
 */
export function endpointResult(person: string, result: Observation) {
  const { image, label, view, done } = result;
  const bytes = image && decodeBase64(image.base64);
  return {
    label,
    labelAssumed: false,
    done,
    outcome: {
      disposition: { state: "ok" },
      label: { confidentiality: [[{ user: person }]], integrity: [] },
      view: {
        text: [{ text: JSON.stringify(view) }],
        attachments: bytes
          ? [{
            digest: encodeHex(sha256(bytes)),
            bytes: bytes.length,
            media_type: "image/png",
          }]
          : [],
      },
      attachment_data: image ? [image.base64] : [],
    },
  };
}
