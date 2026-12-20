/** Formats resolved cell links as Markdown text for note projections. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

/** The printable fields of a normalized cell link. */
export type NormalizedLink = {
  /** Scheme and identifier of the destination. */
  id?: string;

  /** Defaults to the enclosing note's space. */
  space?: string;

  /** One of `space`, `user` or `session`. */
  scope?: string;

  /** Property names in order from the destination root. */
  path?: string[];
};

/** Escapes one JSON Pointer segment, including an empty segment. */
function segment(value: string): string {
  return value.replace(/~/g, "~0").replace(/\//g, "~1");
}

/** A slash belongs to each component, including a final empty one. */
function renderPath(path: string[]): string {
  return path.map((part) => "/" + segment(part)).join("");
}

/** Formats a destination relative to the enclosing note's space. */
export function linkAddress(
  link: NormalizedLink,
  contextSpace: string | undefined,
): string | undefined {
  const id = link.id ?? "";
  if (id === "") return undefined;
  const space = link.space ?? contextSpace ?? "";
  if (
    (link.space !== undefined || contextSpace !== undefined) &&
    (space === "" || space.includes("/") || space.includes("@") ||
      space.includes("#") || (space.includes(":") && !space.startsWith("did:")))
  ) {
    throw new Error("Invalid reference space.");
  }
  const scope = link.scope ?? "space";
  if (scope !== "space" && scope !== "user" && scope !== "session") {
    throw new Error("Invalid reference scope.");
  }
  const qualifier: string = contextSpace !== undefined && scope === "space"
    ? ""
    : "@" + scope;
  const prefix = space === (contextSpace ?? "") ? "/" : "//" + space + "/";
  const empty: string[] = [];
  const tail = renderPath(link.path ?? empty);
  return prefix + segment(id) + qualifier + tail;
}

/** The rendering context supplies the note's space when known. */
type Input = NormalizedLink & { contextSpace?: string };

/** Produces display text only. A cell link cannot resolve to a row. */
export default pattern((s: PatternState<Input>) => ({
  address: linkAddress(s, s.contextSpace),
}));
