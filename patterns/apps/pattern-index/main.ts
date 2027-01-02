/**
 * An index of published patterns. A row points at a publication by its
 * coordinates and carries the signed release statements, so a reader can
 * verify a listing without trusting the index. The index stores no pattern.
 */

import {
  type AdmitsSender,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  type RequiresOwner,
  searchText,
} from "@commonfabric/pattern-language";

/**
 * The most rows the index holds. Whoever can reach `share` can fill the
 * index up to here, and nothing else bounds them. A handler that looks a row
 * up loads every row, because a row holds arrays, so the ceiling also bounds
 * what one event reads.
 */
const CEILING = 1000;

/** The most earlier statements a row carries, one for each earlier release. */
const HISTORY = 64;

/** The most characters of one signed statement in hexadecimal. */
const STATEMENT = 65536;

/**
 * The most signal rows the index holds. A sender adds at most one for each
 * listing, and a sender is any key, so this is the only bound on them.
 */
const SIGNALS = 10000;

const NAME = 120;
const DESCRIPTION = 2000;
const TAGS = 16;
const TAG = 48;
const PARENTS = 8;
const REASON = 500;

/** A release of another publication that the sharer says this one builds on. */
interface Parent {
  space: string;
  lineage: string;
  publisher: string;
  number: number;
}

/** One publication, as its sharer described it. */
interface Entry {
  /** The order of arrival, which is the order of `publications`. */
  rank: number;
  space: string;
  lineage: string;

  /** The publisher's identifier as the sharer wrote it. A reader verifies it. */
  publisher: string;

  /** Who sent the row. Only this principal changes or withdraws it. */
  sharer: Principal;

  /** The newest signed release statement, in hexadecimal. */
  release: string;

  /** The statements of the earlier releases, from the first. */
  history: string[];
  name: string;
  description: string;
  tags: string[];

  /** The tags as one text, for the search index. */
  tagText: string;
  parents: Parent[];

  /** The day the row arrived, in days since 1970. */
  sharedDay: number;
  hidden: boolean;
  hiddenReason: string;
  featured: boolean;

  /**
   * How many senders have a signal row for the listing, and how many of those
   * kept. A view that counted the signal rows for each listing would read them
   * all for each, so `signal` keeps the two numbers here.
   */
  seeded: Default<number, 0>;
  kept: Default<number, 0>;
}

// CFC debt: a signal row is public. Who signaled stays secret only because the
// client signs with a key made for the one listing. With real CFC the row
// would be confidential to the person who sent it, and an approved function
// would release the counts. The README's "CFC debt" section has the policy.
/**
 * What one sender says about one listing. It holds plain values only, so a
 * handler looks one up without reading the others.
 */
interface Signal {
  space: string;
  lineage: string;

  /**
   * The key that signed it, which a client uses for this listing only. A key
   * that acts for a person is stored as itself and not as that person.
   */
  sender: Principal;

  /** Whether the sender kept using what it built from the listing. */
  kept: boolean;

  /** The day the row last changed, in days since 1970. */
  day: number;
}

interface State {
  entries: PerSpace<Default<Entry[], []>>;

  /** How many rows have ever arrived. */
  arrived: PerSpace<Default<number, 0>>;
  signals: PerSpace<Default<Signal[], []>>;

  /** How many signal rows there are. Counting the rows would read them all. */
  signaled: PerSpace<Default<number, 0>>;
}

interface Share {
  space: string;
  lineage: string;
  publisher: string;
  release: string;
  history?: string[];
  name: string;
  description?: string;
  tags?: string[];
  parents?: Parent[];
}

/** Whether `text` is `digits` lowercase hexadecimal digits, or any even count. */
function isHex(text: string, digits?: number): boolean {
  return /^([0-9a-f]{2})+$/.test(text) &&
    (digits === undefined || text.length === digits);
}

function isStatement(text: string): boolean {
  return text.length <= STATEMENT && isHex(text);
}

/** Whether `text` has the form of an ML-DSA-65 principal's identifier. */
function isIdentifier(text: string): boolean {
  return /^did:peer:3zQm[1-9A-HJ-NP-Za-km-z]{44}$/.test(text);
}

/** Refuses a listing that no reader could verify or show. */
function check(event: Share): void {
  if (!isIdentifier(event.space) || !isIdentifier(event.publisher)) {
    throw new Error("Name the space and the publisher by their identifiers.");
  }
  if (!isHex(event.lineage, 64)) {
    throw new Error("A lineage is 64 lowercase hexadecimal digits.");
  }
  const history = event.history ?? [];
  if (
    !isStatement(event.release) || history.length > HISTORY ||
    !history.every(isStatement)
  ) {
    throw new Error("Send each signed release statement in hexadecimal.");
  }
  const name = event.name.trim();
  if (name === "" || name.length > NAME) {
    throw new Error("A listing needs a short name.");
  }
  if ((event.description ?? "").length > DESCRIPTION) {
    throw new Error("The description is too long.");
  }
  const tags = event.tags ?? [];
  if (
    tags.length > TAGS ||
    !tags.every((tag) => /^[a-z0-9][a-z0-9-]*$/.test(tag) && tag.length <= TAG)
  ) {
    throw new Error("Tags are a few lowercase words.");
  }
  const parents = event.parents ?? [];
  if (
    parents.length > PARENTS ||
    !parents.every((parent) =>
      isIdentifier(parent.space) && isIdentifier(parent.publisher) &&
      isHex(parent.lineage, 64) && Number.isSafeInteger(parent.number) &&
      parent.number > 0
    )
  ) {
    throw new Error("Name each parent by its coordinates and release number.");
  }
}

/**
 * Lists a publication, or replaces the listing its sender shared before.
 * A later release carries every earlier statement in `history`, and the
 * statement it replaces has to be the last of them.
 */
const share = handler<AdmitsSender<Share>, State>(
  (event, state, { issuer, utcDay }) => {
    check(event);
    const history = event.history ?? [];
    const tags = event.tags ?? [];
    const known = state.entries.find((row) =>
      row.space === event.space && row.lineage === event.lineage
    );
    if (known === undefined) {
      if (state.entries.length >= CEILING) {
        throw new Error("The index is full.");
      }
      state.arrived += 1;
      state.entries.push({
        rank: state.arrived,
        space: event.space,
        lineage: event.lineage,
        publisher: event.publisher,
        sharer: issuer,
        release: event.release,
        history,
        name: event.name.trim(),
        description: event.description ?? "",
        tags,
        tagText: tags.join(" "),
        parents: event.parents ?? [],
        sharedDay: utcDay,
        hidden: false,
        hiddenReason: "",
        featured: false,
        seeded: 0,
        kept: 0,
      });
      return;
    }
    if (known.sharer !== issuer || known.publisher !== event.publisher) {
      throw new Error("Somebody else listed this publication.");
    }
    if (event.release !== known.release) {
      const replaced = known.history.length;
      if (
        history.length <= replaced || history[replaced] !== known.release ||
        !known.history.every((statement, at) => history[at] === statement)
      ) {
        throw new Error("A later release continues the listed history.");
      }
      known.release = event.release;
      known.history = history;
    }
    known.name = event.name.trim();
    known.description = event.description ?? "";
    known.tags = tags;
    known.tagText = tags.join(" ");
    known.parents = event.parents ?? [];
  },
);

/** Removes the listing its sender shared. The publication itself stays. */
const unshare = handler<
  AdmitsSender<{ space: string; lineage: string }>,
  State
>(
  ({ space, lineage }, state, { issuer }) => {
    const known = state.entries.find((row) =>
      row.space === space && row.lineage === lineage
    );
    if (known === undefined || known.sharer !== issuer) {
      throw new Error("You have no such listing.");
    }
    // Sharing again would list it anew, so only an owner removes a hidden one.
    if (known.hidden) throw new Error("An owner has hidden this listing.");
    // The signal rows go with the listing, so whoever lists these coordinates
    // next starts from no counts.
    const sent = state.signals.filter((row) =>
      row.space === space && row.lineage === lineage
    );
    state.signaled -= sent.length;
    for (const row of sent) state.signals.remove(row);
    state.entries.remove(known);
  },
);

/**
 * Hides a listing from every list with a reason, features it, or removes it,
 * which lets somebody else share those coordinates.
 */
const curate = handler<
  RequiresOwner<{
    space: string;
    lineage: string;
    hidden?: boolean;
    reason?: string;
    featured?: boolean;
    remove?: boolean;
  }>,
  State
>(({ space, lineage, hidden, reason, featured, remove }, state) => {
  const known = state.entries.find((row) =>
    row.space === space && row.lineage === lineage
  );
  if (known === undefined) throw new Error("No such listing.");
  if (remove === true) {
    const sent = state.signals.filter((row) =>
      row.space === space && row.lineage === lineage
    );
    state.signaled -= sent.length;
    for (const row of sent) state.signals.remove(row);
    state.entries.remove(known);
    return;
  }
  if ((reason ?? "").length > REASON) throw new Error("Shorten the reason.");
  if (hidden !== undefined) {
    known.hidden = hidden;
    known.hiddenReason = hidden ? reason ?? "" : "";
  }
  if (featured !== undefined) known.featured = featured;
});

/**
 * Records that the sender started a build from a listing (`seeded`), kept
 * using what it built (`kept`), or stopped (`dropped`). A sender has one row
 * for a listing, so it counts once there however often it sends.
 */
const signal = handler<
  AdmitsSender<{
    space: string;
    lineage: string;
    kind: "seeded" | "kept" | "dropped";
  }>,
  State
>(({ space, lineage, kind }, state, { sessionKey, utcDay }) => {
  const listed = state.entries.find((row) =>
    row.space === space && row.lineage === lineage
  );
  if (listed === undefined || listed.hidden) {
    throw new Error("No such listing.");
  }
  const known = state.signals.find((row) =>
    row.space === space && row.lineage === lineage &&
    row.sender === sessionKey
  );
  if (known === undefined) {
    if (kind === "dropped") return;
    if (state.signaled >= SIGNALS) {
      throw new Error("The index holds no more signals.");
    }
    state.signaled += 1;
    listed.seeded += 1;
    if (kind === "kept") listed.kept += 1;
    state.signals.push({
      space,
      lineage,
      sender: sessionKey,
      kept: kind === "kept",
      day: utcDay,
    });
    return;
  }
  // Starting another build from a listing leaves what the sender kept.
  if (kind === "seeded" || known.kept === (kind === "kept")) return;
  known.kept = kind === "kept";
  known.day = utcDay;
  listed.kept += kind === "kept" ? 1 : -1;
});

/** What a card shows about a listing beyond its signed statements. */
function card(row: Entry) {
  return {
    space: row.space,
    lineage: row.lineage,
    publisher: row.publisher,

    // The authenticated sender. A client that knows the publisher's principal
    // compares the two, which the index cannot.
    sharer: row.sharer,
    number: row.history.length + 1,
    name: row.name,
    description: row.description,
    tags: row.tags,
    parents: row.parents,
    featured: row.featured,
    sharedDay: row.sharedDay,

    // How many senders started a build from the listing, and how many of
    // them kept using what they built.
    seeded: row.seeded,
    kept: row.kept,
  };
}

export const PatternIndex = pattern((state: PatternState<State>) => {
  return {
    // Exactly the fields that a reader verifies. A reader refuses a row with
    // any other field, so a card's fields are in `cards`. Each chain starts at
    // the collection, which makes every listing a row of the view. A chain
    // from a local value gives one row that holds them all.
    publications: state.entries.filter((row) => !row.hidden).toSorted((a, b) =>
      a.rank - b.rank
    ).map((row) => ({
      history: row.history,
      lineage: row.lineage,
      name: row.name,
      publisher: row.publisher,
      release: row.release,
      space: row.space,
      tags: row.tags,
    })),
    cards: state.entries.filter((row) => !row.hidden).toSorted((a, b) =>
      Number(b.featured) - Number(a.featured) || a.rank - b.rank
    ).map(card),
    // The cards again, with the listings that the most senders kept first.
    favorites: state.entries.filter((row) => !row.hidden).toSorted((a, b) =>
      b.kept - a.kept || b.seeded - a.seeded || a.rank - b.rank
    ).map(card),
    matches: (text: string) =>
      searchText(state.entries, text, {
        fields: (row) => [row.name, row.tagText, row.description],
        weights: [3, 2, 1],
        prefix: true,
      }).filter((hit) => !hit.row.hidden).slice(0, 50).map((hit) =>
        card(hit.row)
      ),
    // Where a listing stands, for whoever knows its coordinates. A hidden
    // listing is in no other view, so its sharer reads the reason here.
    status: (at: { space: string; lineage: string }) =>
      state.entries.filter((row) =>
        row.space === at.space && row.lineage === at.lineage
      ).map((row) => ({
        number: row.history.length + 1,
        hidden: row.hidden,
        reason: row.hiddenReason,
        featured: row.featured,
      })),
    share: share(state),
    unshare: unshare(state),
    curate: curate(state),
    signal: signal(state),
  };
});
