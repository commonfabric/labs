/**
 * `loom search` released to a site: the main agent asks for the person's data
 * to enter into a locked-down session. The command host searches, putting on
 * each hit its label and the facts the declassifiers read, and the harness
 * runs every hit through the declassifiers, as trusted code, for a release
 * to that session's site under the consent the run holds. Each hit they
 * release reaches the main agent as a value reference, which it enters blind
 * with `browser_act`, or hands to a reader agent on that session, and whose
 * label lets it onto that site alone. A hit with no value to enter, such as a
 * message, is only for a reader. Nothing about the hits no declassifier
 * released comes back, not even how many there were, and no source's status:
 * a source a declassifier needs and the search lacks is reported as missing.
 * Whatever a search answers, a failure included, tells of the person's data,
 * and goes to that site alone; so does everything the main agent does from
 * then on.
 */

import type { JSONSchema } from "@commonfabric/api";
import { cfcAtom } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  answerReleased,
  caveatsAlone,
  type DeclassifierHit,
  DETAIL_KINDS,
  type HitFacts,
  missingSources,
  type Release,
  type ReleasedHit,
  releasedHits,
  searchedConfidentiality,
} from "../browsing/declassifiers.ts";
import {
  BROWSING_CONSENT_ENDED,
  BROWSING_GRANT_ENDED,
} from "../browsing/sessions.ts";
import {
  browsingCeilingOf,
  browsingInertLabel,
  releasedToSiteAtom,
} from "../cfc-browsing.ts";
import type { CfcConfClause, IFCLabel } from "../labels.ts";
import { runLoomCommand } from "../loom-commands.ts";
import type { HarnessToolDefinition } from "./types.ts";

/** Why a search whose answer holds an unlabeled hit is refused. */
const UNLABELED = "the search answered with an unlabeled hit";

/** What the main agent may observe. */
const MAIN_CEILING = browsingCeilingOf("main");

/** The command host's command for a search. */
export const LOOM_SEARCH_COMMAND = "search.query";

/** The most released hits one call returns, and how many when it names none. */
const MAX_RELEASED_HITS = 20;

/** The most hits search gives, all of which the declassifiers read. */
const SEARCH_MAX_HITS = 100;

/** The code the command host refuses a search with when it has no source. */
export const NO_SOURCE_CODE = "no-releasable-source";

/** What a `loom_search_released` call carries. */
export interface LoomSearchReleasedToolInput {
  query?: string;
  session?: string;
  limit?: number;
}

/** One released hit, as the main agent holds it. */
export interface LoomReleasedHit {
  /**
   * The value reference to enter with `browser_act`'s `valueRef`, or to hand
   * a logged-in agent with `ask_agent`'s `values`.
   */
  valueRef: string;

  /** Whether the hit holds a value to enter; one that does not is to read. */
  enterable: boolean;

  /** The site the hit was released to, and the declassifier that did. */
  release: ReleasedHit["release"];

  /** The hit's kind, which the declassifier names. */
  kind: string;
}

/** A source a declassifier needed and the search does not have. */
export interface LoomMissingSource {
  declassifier: string;
  source: string;
  reason: string;
}

/** What `loom_search_released` returns. */
export type LoomSearchReleasedToolOutput =
  | {
    outputId: string;
    status: "ok";
    hits: LoomReleasedHit[];
    missing: LoomMissingSource[];

    /**
     * Whether the search stopped short or this result omits released hits.
     */
    truncated: boolean;
    cfc: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "error";
    code:
      | "invalid_input"
      | "not_allowed"
      | "refused"
      | "failed";
    message: string;

    /** The label of what a search that ran tells. */
    cfc?: { observedLabel: IFCLabel };
  };

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    query: {
      type: "string",
      description:
        "What to find in the person's data, such as their email address or the code the site just sent them.",
    },
    session: {
      type: "string",
      description: "The locked-down session whose site the data is for.",
    },
    limit: {
      type: "integer",
      minimum: 1,
      maximum: MAX_RELEASED_HITS,
      description: "The most hits to return.",
    },
  },
  required: ["query", "session"],
  additionalProperties: false,
};

export const loomSearchReleasedTool: HarnessToolDefinition<
  LoomSearchReleasedToolInput,
  LoomSearchReleasedToolOutput
> = {
  descriptor: {
    toolId: "loom_search_released",
    title: "Loom Search Released",
    description:
      "Search the person's data for something to enter into a locked-down session's site, such as their username, email address, phone number, or a code the site sent them. Only what the person's declassifiers release to that site comes back, as value references you enter with browser_act's valueRef without reading them.",
    effectClass: "read",
    inputSchema: INPUT_SCHEMA,
    tags: ["loom", "browsing"],
  },
  async invoke(context, input) {
    const outputId = context.nextOutputId("loom_search_released");
    const fail = (
      code: Extract<LoomSearchReleasedToolOutput, { status: "error" }>["code"],
      message: string,
    ): LoomSearchReleasedToolOutput => ({
      outputId,
      status: "error",
      code,
      message,
    });
    const access = context.browsing;
    if (access?.role !== "main") {
      return fail(
        "not_allowed",
        "loom_search_released belongs to the main agent",
      );
    }
    if (access.sessions.namesPassage(JSON.stringify(input))) {
      return fail(
        "not_allowed",
        "a passage reference goes only into your answer to the person",
      );
    }
    const config = context.loomCommands;
    if (config === undefined) {
      return fail("not_allowed", "this run has no command host to search");
    }
    if (!access.sessions.consented) {
      return fail("refused", BROWSING_CONSENT_ENDED);
    }
    const { query, session: name, limit } = input;
    if (typeof query !== "string" || query.trim() === "") {
      return fail("invalid_input", "loom_search_released needs a query");
    }
    const session = name === undefined
      ? undefined
      : access.sessions.session(name);
    if (session?.kind !== "locked-down" || session.site === null) {
      return fail(
        "invalid_input",
        "loom_search_released names the locked-down session the data is for",
      );
    }
    if (
      limit !== undefined &&
      !(Number.isInteger(limit) && limit >= 1 && limit <= MAX_RELEASED_HITS)
    ) {
      return fail(
        "invalid_input",
        `limit is a whole number from 1 to ${MAX_RELEASED_HITS}`,
      );
    }
    const { person, consent } = access.sessions;
    // What is released rests on the consent the run holds as it searches, so
    // a standing grant among it that ends before the release releases nothing.
    const grant = access.sessions.standingGrantEnds;
    const site = session.site;
    const release: Release = {
      site,
      // A release the declassifiers do not tie to one request's words cites
      // the first, so a release made while the run holds a standing grant
      // rests on it, and ends with it.
      consents: [
        ...consent.standingGrants.map((grant) => ({
          reference: `want:${grant.want}`,
          words: grant.text,
        })),
        ...consent.intents.map((intent) => ({
          reference: intent.authorizedBy,
          words: intent.prompt,
        })),
      ],
    };
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
    // Which hits there are, whether there are any, and which sources are
    // missing is the person's data that the declassifiers decided on for the
    // site, so every answer carries a clause released to the site.
    const answerLabel: CfcConfClause[] = [
      { anyOf: [cfcAtom.user(person), releasedToSiteAtom(person, site)] },
    ];
    const searched = (
      code: "refused" | "failed",
      message: string,
      beside: readonly CfcConfClause[] = [],
    ): LoomSearchReleasedToolOutput => ({
      outputId,
      status: "error",
      code,
      message,
      cfc: { observedLabel: browsingInertLabel([...answerLabel, ...beside]) },
    });
    // Whole previews, since a one-time code ends its message, and as many
    // hits as search gives, so the hits withheld take places the limit counts
    // only beyond the hundredth hit.
    const answer = await runLoomCommand(config, {
      command: LOOM_SEARCH_COMMAND,
      args: { query, peek: true, limit: SEARCH_MAX_HITS },
    }, context.signal);
    if (answer.status !== "ok") {
      return searched("failed", "the search did not complete");
    }
    // The answer is its hits and each source's status, the outputs of the
    // command host's envelope; a host that says it refused is believed, and
    // one that sends no hits has answered nothing.
    const { body } = answer;
    const outputs = isObjectNotArray(body.outputs) ? body.outputs : {};
    if (body.ok === false || !Array.isArray(outputs.hits)) {
      return searched(
        "refused",
        body.code === NO_SOURCE_CODE
          ? "no connected source can be searched"
          : "the command host refused the search",
      );
    }
    // Which hits there are depends on all that were searched, so the answer
    // carries what their labels hold that the person may not release. A hit
    // that cannot be read, or says nothing of whose it is, leaves nothing to
    // say of any, and an answer that may depend on it goes to no site.
    const hits: DeclassifierHit[] = [];
    for (const hit of outputs.hits) {
      const read = declassifierHitOf(hit);
      if (read === undefined) {
        return searched("refused", UNLABELED, [cfcAtom.user(person)]);
      }
      hits.push(read);
    }
    const searchedLabel = searchedConfidentiality(hits, person);
    if (searchedLabel === undefined) {
      return searched("refused", UNLABELED, [cfcAtom.user(person)]);
    }
    // Search reads only sources whose clauses are the person's or caveats
    // (CFC §13.13.19.8); an answer one of any other kind took part in is
    // released to no one.
    const confidentiality = [...answerLabel, ...searchedLabel];
    if (
      !searchedLabel.every(caveatsAlone) ||
      !access.sessions.admits(MAIN_CEILING, confidentiality)
    ) {
      return searched(
        "refused",
        "the search read data that is not the person's to release",
        searchedLabel,
      );
    }
    const candidates = await releasedHits(
      release,
      hits,
      person,
      (hosts) => access.sessions.siteOf(hosts, context.signal),
    );
    const released = candidates.slice(0, limit ?? MAX_RELEASED_HITS);
    context.signal?.throwIfAborted();
    if (grant?.aborted === true) {
      return searched("refused", BROWSING_GRANT_ENDED, searchedLabel);
    }
    const statuses = isObjectNotArray(outputs.source_status)
      ? outputs.source_status
      : {};
    const missing = missingSources(
      release,
      Object.entries(statuses).flatMap(([source, row]) =>
        answered(row) ? [source] : []
      ),
    );
    // Everything the answer says is from a set the harness fixes, and the
    // values stay behind references.
    const truncated = outputs.truncated === true ||
      candidates.length > released.length;
    const reported: LoomReleasedHit[] = released.map((hit) => {
      const { ifc, release: { by }, ...value } = hit;
      return {
        valueRef: access.sessions.mintRef({
          kind: "value",
          ...(hit.value !== undefined ? { value: hit.value } : {}),
          content: JSON.stringify(value),
          description: `the person's ${
            hit.kind.replaceAll("-", " ")
          }, released for ${site} by ${by}`,
          confidentiality: ifc.confidentiality,
          release: { site, by, intentId: ifc.integrity[0].intentId },
        }),
        enterable: hit.value !== undefined,
        release: hit.release,
        kind: hit.kind,
      };
    });
    const { integrity = [], ...observed } = browsingInertLabel(confidentiality);
    return {
      outputId,
      status: "ok",
      hits: reported,
      missing,
      truncated,
      cfc: {
        observedLabel: {
          ...observed,
          integrity: [
            ...integrity,
            {
              ...answerReleased(release, person, {
                hits: reported.map(({ valueRef: _, ...rest }) => rest),
                missing,
                truncated,
              }),
            },
            ...released.flatMap(({ ifc }) =>
              ifc.integrity.map((evidence) => ({ ...evidence }))
            ),
          ],
        },
      },
    };
  },
};

/**
 * Whether a search source's status says it answered: `ok`, or a warning
 * beside an answer.
 */
const answered = (row: unknown): boolean =>
  isObjectNotArray(row) && typeof row.status === "string" &&
  (row.status === "ok" || row.status.startsWith("warning"));

/**
 * Helper for {@link loomSearchReleasedTool}, which reads one hit as the
 * declassifiers do: its source, the text a release may hold, its label as
 * given, and the facts CFS vouches for, or `undefined` for what is not a
 * hit. Facts of a shape the declassifiers do not know are left out, so such
 * a hit releases nothing.
 */
const declassifierHitOf = (hit: unknown): DeclassifierHit | undefined => {
  if (!isObjectNotArray(hit) || typeof hit.sourceSystem !== "string") {
    return undefined;
  }
  const text = (field: unknown) =>
    typeof field === "string" ? field : undefined;
  const facts = factsOf(hit.facts);
  const collectionId = text(hit.collectionId);
  const title = text(hit.title);
  const snippet = text(hit.snippet);
  return {
    sourceSystem: hit.sourceSystem,
    ...(collectionId !== undefined ? { collectionId } : {}),
    ...(title !== undefined ? { title } : {}),
    ...(snippet !== undefined ? { snippet } : {}),
    ...("ifc" in hit ? { ifc: hit.ifc } : {}),
    ...(facts !== undefined ? { facts } : {}),
  };
};

/** Helper for {@link declassifierHitOf}, which reads a hit's facts. */
const factsOf = (facts: unknown): HitFacts | undefined => {
  if (!isObjectNotArray(facts)) {
    return undefined;
  }
  if (
    facts.kind === "mail" && typeof facts.fromDomain === "string" &&
    typeof facts.sentByPerson === "boolean" &&
    (facts.dmarcAligned === undefined ||
      typeof facts.dmarcAligned === "boolean")
  ) {
    return {
      kind: "mail",
      fromDomain: facts.fromDomain,
      sentByPerson: facts.sentByPerson,
      ...(facts.dmarcAligned !== undefined
        ? { dmarcAligned: facts.dmarcAligned }
        : {}),
    };
  }
  if (
    facts.kind === "message" && typeof facts.receivedByPerson === "boolean" &&
    typeof facts.clipped === "boolean"
  ) {
    return {
      kind: "message",
      receivedByPerson: facts.receivedByPerson,
      clipped: facts.clipped,
    };
  }
  const kind = DETAIL_KINDS.find((known) => known === facts.kind);
  return kind !== undefined && typeof facts.value === "string" &&
      (facts.owner === undefined || typeof facts.owner === "boolean")
    ? {
      kind,
      value: facts.value,
      ...(facts.owner !== undefined ? { owner: facts.owner } : {}),
    }
    : undefined;
};
