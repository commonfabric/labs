// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A question points at the page that owns the decision. */

import {
  type AdmitsSender,
  type AuthoredForCurrentUser,
  type CurrentPrincipal,
  type Default,
  handler,
  type InstanceRef,
  isSyncing,
  isUnavailable,
  type MaxConfidentiality,
  type PerSpace,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
  type Verb,
  type WriteAuthorizedBy,
  type WritePolicyAnyOf,
} from "@commonfabric/pattern-language";

export type Asked = InstanceRef<{ title: string; done: boolean }>;

type Request = { shows: Asked; why: string };
type Question = Request & { id: string; asker: Principal };

/** Any root with this interface can take questions. */
export type Asking = {
  ask: Verb<Request>;
  withdraw: Verb<{ id: string }>;
  asks: Question[];
};

type Private<T> = PerSpace<
  MaxConfidentiality<
    T,
    readonly [{
      type: "https://commonfabric.org/cfc/atom/User";
      subject: CurrentPrincipal;
    }]
  >
>;

interface Entry {
  id: string;
  shows: Asked;
  // Only ask supplies a reason. Removing the question writes the reason too.
  why: AuthoredForCurrentUser<
    WritePolicyAnyOf<string, [
      WriteAuthorizedBy<unknown, typeof ask>,
      WriteAuthorizedBy<unknown, typeof dismiss>,
      WriteAuthorizedBy<unknown, typeof dismissAsker>,
      WriteAuthorizedBy<unknown, typeof pruneQuestions>,
    ]>
  >;
  asker: RepresentsCurrentUser<Principal>;
}

interface Withdrawal {
  id: string;
  asker: RepresentsCurrentUser<Principal>;
}

/** The inbox shares the confidentiality ceiling of Home's offers. */
export interface Questions {
  questions: Private<Default<Entry[], []>>;
  withdrawals: Private<Default<Withdrawal[], []>>;
}

export const ask = handler<AdmitsSender<Request>, Questions>(
  (event, state, { issuer, random }) => {
    if (event.why.length > 500) throw new Error("A reason is too long.");
    // Returning a counter would tell the asker how many other questions arrived.
    const id = `${random()}-${random()}`;
    state.questions.push({
      id,
      shows: event.shows,
      why: event.why,
      asker: issuer,
    });
    return id;
  },
);

export const withdraw = handler<AdmitsSender<{ id: string }>, Questions>(
  ({ id }, state, { issuer }) => {
    // As with an offer, a sender can append without reading the owner's inbox.
    if (id.length > 64) throw new Error("A question identifier is too long.");
    state.withdrawals.push({ id, asker: issuer });
  },
);

export const dismiss = handler<RequiresOwner<{ question: Entry }>, Questions>(
  ({ question }, state) => {
    state.questions.remove(question);
  },
);

export const dismissAsker = handler<
  RequiresOwner<{ question: Entry }>,
  Questions
>(({ question }, state) => {
  const same = state.questions.filter((row) => row.asker === question.asker);
  for (const row of same) state.questions.remove(row);
});

/** Keep the link while the page cannot tell us whether the decision was made. */
export function pendingQuestion(row: Entry, withdrawals: Withdrawal[]) {
  const withdrawn = withdrawals.some((w) =>
    w.id === row.id && w.asker === row.asker
  );
  if (withdrawn) return false;
  return isSyncing(row.shows.done) || isUnavailable(row.shows.done) ||
    !row.shows.done;
}

/** Reclaim closed questions and the notices that removed them in one event. */
export const pruneQuestions = handler<RequiresOwner<void>, Questions>(
  (_, state) => {
    const closed = state.questions.filter((row) =>
      !pendingQuestion(row, state.withdrawals)
    );
    for (const row of closed) state.questions.remove(row);
    for (const notice of state.withdrawals) state.withdrawals.remove(notice);
  },
);

export function questionTitle(row: Entry) {
  if (isSyncing(row.shows.title)) return "Waiting for the server";
  if (isUnavailable(row.shows.title)) return "Not found";
  return row.shows.title;
}

export function questionsView(rows: Entry[]) {
  return rows.map((row) => ({
    id: row.id,
    shows: row.shows,
    why: row.why,
    asker: row.asker,
  }));
}

export function homeTitle(rows: Entry[]) {
  return rows.length === 0 ? "Home" : `Home (${rows.length})`;
}
