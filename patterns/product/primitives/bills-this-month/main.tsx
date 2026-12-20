/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Pairs likely bills with payments by distinctive whole merchant words. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Only header fields participate in matching. */
export interface BillHeader {
  subject: string;
  sender: string;
  received_at?: string;
}

/** The merchant, description and category determine eligibility. */
export interface BillTransaction {
  merchant_name: string;
  name?: string;
  amount: number;
  date?: string;
  category_primary?: string;
}

/** The provider selects the month's rows. */
export type BillsThisMonthInput = {
  headers: Default<BillHeader[], []>;
  transactions: Default<BillTransaction[], []>;
};

function normalize(value: string): string {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
}

/** Matches whole words and phrases even beside punctuation. */
function mentions(value: string, words: readonly string[]): boolean {
  const text = ` ${normalize(value)} `;
  return words.some((word) => text.includes(` ${word} `));
}

/** Assigns each side at most once, preferring stronger matches, then input order. */
export const BillsThisMonth = pattern(
  (s: PatternState<BillsThisMonthInput>) => {
    /** The words in a subject or sender that make an email look like a bill. */
    const BILL_WORDS: readonly string[] = [
      "bill",
      "invoice",
      "payment due",
      "amount due",
      "statement",
      "autopay",
      "auto pay",
      "renewal",
      "receipt",
      "past due",
      "overdue",
      "subscription",
    ];

    /** The words in a merchant name that make a payment look like a bill. */
    const VENDOR_WORDS: readonly string[] = [
      "electric",
      "energy",
      "power",
      "gas",
      "water",
      "internet",
      "broadband",
      "mobile",
      "phone",
      "insurance",
      "rent",
      "mortgage",
      "utility",
      "utilities",
      "subscription",
    ];

    const bills = s.headers.filter((h) =>
      mentions(h.subject, BILL_WORDS) || mentions(h.sender, BILL_WORDS)
    );
    const payments = s.transactions.filter((t) =>
      t.category_primary === "RENT_AND_UTILITIES" ||
      mentions(t.merchant_name, VENDOR_WORDS) ||
      mentions(t.name ?? "", VENDOR_WORDS)
    );
    const merchants = payments.map((t) => normalize(t.merchant_name)).filter(
      (n) => n.split(" ").some((w) => w.length >= 3),
    );
    const candidates = bills.flatMap((h, hi) =>
      payments.map((t, ti) => {
        const name = normalize(t.merchant_name);
        const tokens = name.split(" ");
        const shared = tokens.filter((word, i) =>
          word.length >= 3 && tokens.indexOf(word) === i &&
          (mentions(h.subject, [word]) || mentions(h.sender, [word])) &&
          (merchants.every((m) => m === name) ||
            merchants.some((m) => !mentions(m, [word])))
        );
        return {
          h,
          t,
          hi,
          ti,
          score: shared.reduce((sum, w) => sum + Math.min(w.length, 12), 0),
          subject: h.subject,
          sender: h.sender,
          merchant: t.merchant_name,
          amount: t.amount || 0,
          date: t.date ?? "",
          matchedOn: shared.join(", "),
        };
      })
    ).filter((c) => c.score > 0).toSorted((a, b) =>
      b.score - a.score || a.hi - b.hi || a.ti - b.ti
    );
    const initial: number[] = [];
    const selected = candidates.reduce(
      (used, c, i) =>
        used.some((j) =>
            candidates.at(j)?.hi === c.hi || candidates.at(j)?.ti === c.ti
          )
          ? used
          : used.concat([i]),
      initial,
    );
    const pairs = candidates.filter((_, i) => selected.includes(i));
    const paid = pairs.map((c) => ({
      subject: c.subject,
      sender: c.sender,
      merchant: c.merchant,
      amount: c.amount,
      date: c.date,
      matchedOn: c.matchedOn,
    }));
    const unpaid = bills.filter((h) => !pairs.some((c) => c.h === h)).map(
      (h) => ({
        subject: h.subject,
        sender: h.sender,
        received_at: h.received_at ?? "",
      }),
    );
    const unmatchedPayments = payments.filter((t) =>
      !pairs.some((c) => c.t === t)
    ).map((t) => ({
      merchant: t.merchant_name || t.name || "Unnamed",
      amount: t.amount || 0,
      date: t.date ?? "",
    }));
    const paidCount = paid.length;
    const unpaidCount = unpaid.length;
    const unmatchedCount = unmatchedPayments.length;
    return {
      name: `Bills this month (${unpaidCount} unpaid, ${paidCount} paid)`,
      paid,
      unpaid,
      unmatchedPayments,
      paidCount,
      unpaidCount,
      unmatchedCount,
      [UI]: (
        <section>
          <h2>Bills this month</h2>
          <h3>Unpaid ({unpaidCount})</h3>
          {unpaid.map((row) => <div>{row.subject} {row.sender}</div>)}
          <h3>Paid ({paidCount})</h3>
          {bills.map((h) => ({
            rank: pairs.findIndex((c) => c.h === h),
            subject: h.subject,
            merchant: pairs.find((c) => c.h === h)?.merchant ?? "",
            amount: pairs.find((c) => c.h === h)?.amount ?? 0,
          })).filter((x) => x.rank >= 0).toSorted((a, b) => a.rank - b.rank)
            .map((row) => (
              <div>
                {row.subject} {row.merchant}{" "}
                <span>{row.amount.toFixed(2)}</span>
              </div>
            ))}
          <h3>Payments with no email ({unmatchedCount})</h3>
          {unmatchedPayments.map((row) => (
            <div>
              {row.merchant} {row.date} <span>{row.amount.toFixed(2)}</span>
            </div>
          ))}
          {paidCount + unpaidCount + unmatchedCount === 0 && (
            <cf-empty-state message="Nothing this month reads as a bill." />
          )}
        </section>
      ),
    };
  },
);
export default BillsThisMonth;
