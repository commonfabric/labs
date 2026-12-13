/** The authoring imports for the compiled row language. */

export type * from "@commonfabric/api/cfc-authoring";
export { cfcAtom } from "@commonfabric/api/cfc-authoring";

export * from "./authoring.ts";
export * from "./dialog/mod.ts";
export type { JSX } from "./jsx-runtime.ts";
export {
  embed,
  type EmbeddingRequest,
  type EmbeddingResult,
  nearest,
  type NearestOptions,
  type NearestResult,
  type SearchSpan,
  searchText,
  type TextSearchOptions,
  type TextSearchResult,
  toVector,
  type Vector,
} from "./search.ts";
