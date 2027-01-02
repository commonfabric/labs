/** What the page stores, and what a neighbor and the owner of a tool can do. */

import {
  type Default,
  handler,
  type Principal,
} from "@commonfabric/pattern-language";

import type { People } from "../../people.ts";
import {
  kindOf,
  type Loan,
  type Ownership,
  type ShedTools,
  type Tool,
} from "./tools.ts";

export interface State extends People {
  tools: ShedTools;
  owners: Default<Ownership[], []>;
  loans: Default<Loan[], []>;
}

/** Whether a tool belongs to this person. */
function owns(owners: Ownership[], tool: Tool, who: Principal): boolean {
  return owners.some((o) => o.tool === tool && o.by === who);
}

/**
 * Takes a tool, or a place in the line for it. When two people press at once,
 * the server runs one event after the other. The first person gets the tool and
 * the second one is next.
 */
export const borrow = handler<{ tool: Tool }, State>(
  ({ tool }, s, { issuer, utcDay }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    if (tool.home) throw new Error("The owner has just taken it home.");
    const line = s.loans.filter((l) => l.tool === tool);
    const mine = line.find((l) => l.by === issuer);
    if (mine === undefined) {
      if (line.length === 0) s.loans.push({ tool, by: issuer, since: utcDay });
      else s.loans.push({ tool, by: issuer });
      return;
    }
    // Whoever has the tool is the first in the line. So nobody has it if the
    // first one still waits.
    if (mine.since === undefined && line.at(0) === mine) mine.since = utcDay;
  },
);

/**
 * Ends a loan, or a place in the line. The owner of the tool can end a loan too,
 * when the tool is in their hands, but not the place of somebody who waits.
 */
export const bringBack = handler<{ loan: Loan }, State>(
  ({ loan }, s, { issuer }) => {
    const ends = loan.since !== undefined && owns(s.owners, loan.tool, issuer);
    if (loan.by !== issuer && !ends) {
      throw new Error("Only the borrower or the owner can say this.");
    }
    s.loans.remove(loan);
  },
);

export const add = handler<{ name: string }, State>(
  ({ name }, s, { issuer }) => {
    const trimmed = name.trim();
    if (trimmed === "") throw new Error("Which tool is it?");
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    s.tools.push({
      name: trimmed,
      kind: kindOf(trimmed),
      days: 7,
      home: false,
    });
    const tool = s.tools.at(-1);
    if (tool !== undefined) s.owners.push({ tool, by: issuer });
  },
);

/** Says that a tool of the shed is the sender's, or that it is not. */
export const claim = handler<{ tool: Tool; mine: boolean }, State>(
  ({ tool, mine }, s, { issuer }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    const owner = s.owners.find((o) => o.tool === tool);
    if (owner === undefined) {
      if (mine) s.owners.push({ tool, by: issuer });
      return;
    }
    if (owner.by !== issuer) throw new Error("Somebody else owns this.");
    if (!mine) s.owners.remove(owner);
  },
);

/**
 * Takes a tool out of the library, or puts it back. Whoever has it now keeps
 * the loan, because the tool still has to come back. The others who waited lose
 * their places.
 */
export const takeHome = handler<{ tool: Tool; home: boolean }, State>(
  ({ tool, home }, s, { issuer }) => {
    if (!owns(s.owners, tool, issuer)) {
      throw new Error("This is not your tool.");
    }
    tool.home = home;
    if (!home) return;
    for (const loan of s.loans.filter((l) => l.tool === tool)) {
      if (loan.since === undefined) s.loans.remove(loan);
    }
  },
);

export const setDays = handler<{ tool: Tool; days: string }, State>(
  ({ tool, days: text }, s, { issuer }) => {
    if (!owns(s.owners, tool, issuer)) {
      throw new Error("This is not your tool.");
    }
    const days = Number(text);
    if (!Number.isInteger(days) || days < 1 || days > 60) {
      throw new Error("Enter a number of days from 1 to 60.");
    }
    tool.days = days;
  },
);

/** Forgets a tool. It has to be at home first, so this takes two steps. */
export const remove = handler<{ tool: Tool }, State>(
  ({ tool }, s, { issuer }) => {
    const owner = s.owners.find((o) => o.tool === tool);
    if (owner === undefined || owner.by !== issuer) {
      throw new Error("This is not your tool.");
    }
    if (!tool.home || s.loans.some((l) => l.tool === tool)) {
      throw new Error("Wait until it is at home.");
    }
    s.owners.remove(owner);
    s.tools.remove(tool);
  },
);
