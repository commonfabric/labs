/** Plain-evaluation reference implementations of text and vector search. */

import { plainSearchNumbers } from "./plain-eval.ts";
import { searchLog } from "./search-log.ts";
import { type SearchToken, tokenize } from "./tokenizer.ts";

/** One matched UTF-16 range in a zero-based field of a row. */
export interface SearchSpan {
  field: number;
  start: number;
  end: number;
}

/** One text search hit, retaining the source row's identity. */
export interface TextSearchResult<Row> {
  row: Row;
  score: number;
  spans: SearchSpan[];
}

/** The fields and match rules for a text search. */
export interface TextSearchOptions<Row> {
  fields(row: Row): readonly string[];
  weights?: readonly number[];
  match?: "all" | "any";
  prefix?: boolean;
}

/** Maximum number of hits exposed by a text search. */
export const SEARCH_RESULT_LIMIT = 1_000;

/** Number of recent matches scored in addition to rare-word hits. */
export const SEARCH_SCORE_LIMIT = 10_000;

/** Find and rank visible rows with the specified ordered BM25 sums. */
export function searchText<Row>(
  rows: readonly Row[],
  query: string,
  options: TextSearchOptions<Row>,
): TextSearchResult<Row>[] {
  const queryTerms = tokenize(query).map(({ term }) => term);
  if (queryTerms.length === 0 || rows.length === 0) return [];

  const exactTerms = options.prefix ? queryTerms.slice(0, -1) : queryTerms;
  const terms = [...new Set(exactTerms)];
  const prefixIndex = terms.length;
  if (options.prefix) terms.push(queryTerms[queryTerms.length - 1]);

  const matches = (token: SearchToken, term: string, index: number) =>
    index === prefixIndex ? token.term.startsWith(term) : token.term === term;
  const tokenized = rows.map((row) => options.fields(row).map(tokenize));
  const fieldCount = tokenized[0].length;
  if (tokenized.some((fields) => fields.length !== fieldCount)) {
    throw new RangeError("Text search fields must have a fixed length");
  }
  const weights = options.weights ?? Array<number>(fieldCount).fill(1);
  if (
    weights.length !== fieldCount ||
    weights.some((weight) => !Number.isFinite(weight) || weight <= 0)
  ) {
    throw new RangeError("Text search needs one positive weight per field");
  }

  const totals = Array<number>(fieldCount).fill(0);
  const documentCounts = Array<number>(terms.length).fill(0);
  const frequencies = tokenized.map((fields) => {
    const rowCounts = terms.map(() => Array<number>(fieldCount).fill(0));
    const spans: SearchSpan[] = [];
    for (const [field, tokens] of fields.entries()) {
      totals[field] += tokens.length;
      for (const token of tokens) {
        let matched = false;
        for (const [index, term] of terms.entries()) {
          if (!matches(token, term, index)) continue;
          rowCounts[index][field]++;
          matched = true;
        }
        if (matched) spans.push({ field, start: token.start, end: token.end });
      }
    }
    for (const [index, counts] of rowCounts.entries()) {
      if (counts.some((count) => count > 0)) documentCounts[index]++;
    }
    return { rowCounts, spans };
  });

  const averages = totals.map((count) => count / rows.length);
  const inverseFrequencies = documentCounts.map((count) =>
    searchLog(1 + (rows.length - count + 0.5) / (count + 0.5))
  );
  const results: TextSearchResult<Row>[] = [];
  const k1 = 1.2;
  const b = 0.75;
  const entryNumbers = plainSearchNumbers(rows);
  const order = Array.from(frequencies.keys()).reverse();
  if (entryNumbers) {
    order.sort((a, b) =>
      entryNumbers[b] > entryNumbers[a]
        ? 1
        : entryNumbers[b] < entryNumbers[a]
        ? -1
        : 0
    );
  }
  let recent = 0;
  const selected = new Set<number>();
  for (const position of order) {
    const { rowCounts, spans } = frequencies[position];
    if (spans.length === 0) continue;
    if (
      options.match !== "any" &&
      rowCounts.some((counts) => counts.every((count) => count === 0))
    ) continue;

    const rare = options.match === "any" &&
      rowCounts.some((counts, i) =>
        documentCounts[i] <= SEARCH_SCORE_LIMIT && counts.some((n) => n > 0)
      );
    if (rare || recent++ < SEARCH_SCORE_LIMIT) selected.add(position);
  }

  // Equal scores retain input order, independent of entry order.
  for (const [position, { rowCounts, spans }] of frequencies.entries()) {
    if (!selected.has(position)) continue;

    let score = 0;
    for (const [term, counts] of rowCounts.entries()) {
      let weightedFrequency = 0;
      for (const [field, frequency] of counts.entries()) {
        const average = averages[field];
        if (average === 0) continue;
        const length = tokenized[position][field].length;
        weightedFrequency += weights[field] * frequency * (k1 + 1) /
          (frequency + k1 * (1 - b + b * length / average));
      }
      score += inverseFrequencies[term] * weightedFrequency;
    }
    results.push({ row: rows[position], score, spans });
  }
  return results.sort((a, b) => b.score - a.score).slice(
    0,
    SEARCH_RESULT_LIMIT,
  );
}

const vectorSource: unique symbol = Symbol();
const components: unique symbol = Symbol();
const model: unique symbol = Symbol();

/** An opaque vector carrying the identity of its source. */
export interface Vector<Source extends string> {
  readonly [vectorSource]: Source;
  readonly [components]: Float32Array;
  readonly [model]: string | undefined;
}

function makeVector<Source extends string>(
  source: Source,
  numbers: readonly number[],
  modelDigest?: string,
): Vector<Source> {
  const values = Float32Array.from(numbers);
  if (values.some((component) => !Number.isFinite(component))) {
    throw new RangeError("A vector component must be finite in 32 bits");
  }
  return {
    [vectorSource]: source,
    [components]: values,
    [model]: modelDigest,
  };
}

/** Construct a vector of single-precision, finite components. */
export function toVector(numbers: readonly number[]): Vector<"numbers"> {
  return makeVector("numbers", numbers);
}

/** The distance metric for nearest-neighbor search. */
export interface NearestOptions {
  metric?: "cosine" | "euclidean";
}

/** A result from the input collection and its distance from the target. */
export interface NearestResult<Row> {
  row: Row;
  distance: number;
}

/** Sum terms in the eight lanes and fixed tree defined by SEARCH-23. */
function sumTerms(length: number, term: (index: number) => number): number {
  const partials = Array<number>(8).fill(0);
  for (let index = 0; index < length; index++) {
    partials[index % 8] += term(index);
  }
  return ((partials[0] + partials[1]) + (partials[2] + partials[3])) +
    ((partials[4] + partials[5]) + (partials[6] + partials[7]));
}

/** Rank visible rows by distance, retaining input order for equal distances. */
export function nearest<Row, Source extends string>(
  rows: readonly Row[],
  key: (row: Row) => Vector<Source> | undefined,
  target: Vector<NoInfer<Source>> | undefined,
  options: NearestOptions = {},
): NearestResult<Row>[] {
  if (target === undefined) return [];
  const expected = target[components];
  const euclidean = options.metric === "euclidean";
  const targetNorm = euclidean ? 0 : sumTerms(
    expected.length,
    (index) => expected[index] * expected[index],
  );
  if (!euclidean && targetNorm === 0) return [];

  const results: NearestResult<Row>[] = [];
  for (const row of rows) {
    const vector = key(row);
    if (
      vector === undefined || vector[vectorSource] !== target[vectorSource] ||
      vector[model] !== target[model]
    ) continue;
    const values = vector[components];
    if (values.length !== expected.length) continue;
    let distance: number;
    if (euclidean) {
      distance = Math.sqrt(sumTerms(values.length, (index) => {
        const difference = values[index] - expected[index];
        return difference * difference;
      }));
    } else {
      const norm = sumTerms(
        values.length,
        (index) => values[index] * values[index],
      );
      if (norm === 0) continue;
      const dot = sumTerms(
        values.length,
        (index) => values[index] * expected[index],
      );
      distance = 1 - dot / (Math.sqrt(norm) * Math.sqrt(targetNorm));
    }
    results.push({ row, distance });
  }
  return results.sort((left, right) => left.distance - right.distance);
}

/** A request for an embedding from a repeatable sink. */
export interface EmbeddingRequest<Sink extends string> {
  readonly sink: Sink;
  readonly text: string;
}

/** The pending, ready, or failed result of an embedding request. */
export interface EmbeddingResult<Sink extends string> {
  readonly pending: boolean;
  readonly result: Vector<Sink> | undefined;
  readonly error: string | undefined;
}

/** Declares a derived request whose response is supplied at the effect boundary. */
export function embed<const Sink extends string>(
  _request: EmbeddingRequest<Sink>,
): EmbeddingResult<Sink> {
  throw new Error("Embedding requires a supplied response");
}

type EmbeddingFixture =
  | { readonly status: "pending" }
  | { readonly status: "error"; readonly message: string }
  | {
    readonly status: "ready";
    readonly modelDigest: string;
    readonly values: readonly number[];
  };

/** Resolves the source-level request against supplied embedding responses. */
export function createEmbedReference(
  lookup: (request: EmbeddingRequest<string>) => EmbeddingFixture | undefined,
): typeof embed {
  return (request) => {
    const response = lookup(request);
    if (response === undefined) throw new Error("Missing embedding fixture");
    switch (response.status) {
      case "pending":
        return { pending: true, result: undefined, error: undefined };
      case "error":
        return { pending: false, result: undefined, error: response.message };
      case "ready":
        return {
          pending: false,
          result: makeVector(
            request.sink,
            response.values,
            response.modelDigest,
          ),
          error: undefined,
        };
      default:
        throw new TypeError("Unsupported embedding fixture status");
    }
  };
}
