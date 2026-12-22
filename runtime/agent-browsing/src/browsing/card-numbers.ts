/**
 * Payment card numbers in the person's words. A run that browses holds each as
 * a reference instead, so that no model reads the number, and only an input on
 * a locked-down session's site enters it.
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";

/** A digit, written in ASCII or in fullwidth form. */
const DIGIT = "[0-9\\uff10-\\uff19]";

/**
 * What may stand between two groups of a card number's digits: white space,
 * zero-width spaces and joiners, dots, slashes, and hyphens, dashes and minus
 * signs, with white space around any of the others.
 */
const SEPARATOR =
  "[\\s\\u200b-\\u200d\\u2060./\\u2010-\\u2015\\u2212\\uff0d-\\uff0f-]+";

/**
 * What may not stand just before or after a run: an ASCII letter or digit, or
 * a fullwidth digit. So the digits inside an identifier or a hexadecimal
 * digest are never taken for a run, while a number written against Chinese,
 * Japanese or Korean words, which put no space around it, still is.
 */
const NOT_BESIDE = "[0-9A-Za-z\\uff10-\\uff19]";

/** A run of digits in groups, as a card number is written. */
const DIGIT_RUN = new RegExp(
  `(?<!${NOT_BESIDE})${DIGIT}+(?:${SEPARATOR}${DIGIT}+)*(?!${NOT_BESIDE})`,
  "g",
);

/** One group of a run's digits, with the separator after it, if any. */
const GROUP = new RegExp(`(${DIGIT}+)(${SEPARATOR})?`, "g");

/** A payment card number found in some words, and where it stands in them. */
export interface CardNumber {
  /** The number's digits, in ASCII. */
  digits: string;

  /** Where the number starts in the words, in UTF-16 code units. */
  start: number;

  /** Where it ends, exclusive. */
  end: number;
}

/**
 * The payment card numbers in `text`, in order. A number is 13 to 19 digits
 * that start with a digit from 2 to 9, as the card networks' numbers do, pass
 * the Luhn check, and are written as cards print them: in one unbroken group;
 * in groups of four, the last of one to four digits; or in groups of four, six
 * and five or four digits. Separators of one kind stand between every two
 * groups: white space, a dot, a slash, or a dash, with or without white space
 * around it. So dates, prices, telephone numbers and order numbers, which
 * group their digits otherwise, are not taken for a card's, nor is a quantity
 * written before one. Of a card printed in five groups, the shortest number
 * is taken, since a security code written after a card is the commoner.
 */
export const cardNumbersIn = (text: string): CardNumber[] =>
  [...text.matchAll(DIGIT_RUN)].flatMap((run) => {
    const groups = [...run[0].matchAll(GROUP)].map((group) => ({
      digits: asciiDigits(group[1]),
      separator: separatorKind(group[2] ?? ""),
      start: run.index + group.index,
      end: run.index + group.index + group[1].length,
    }));
    const found: CardNumber[] = [];
    let start = 0;
    while (start < groups.length) {
      const end = cardEndingAfter(groups, start);
      if (end === undefined) {
        start++;
        continue;
      }
      found.push({
        digits: groups.slice(start, end + 1).map((group) => group.digits)
          .join(""),
        start: groups[start].start,
        end: groups[end].end,
      });
      start = end + 1;
    }
    return found;
  });

/**
 * Helper for {@link cardNumbersIn}: the index of the group that ends the
 * shortest card number starting at `groups[start]`, if one does.
 */
const cardEndingAfter = (
  groups: readonly { digits: string; separator: string }[],
  start: number,
): number | undefined => {
  if (!/^[2-9]/.test(groups[start].digits)) return undefined;
  let digits = "";
  for (let end = start; end < groups.length; end++) {
    digits += groups[end].digits;
    if (digits.length > 19) return undefined;
    const lengths = groups.slice(start, end + 1).map((group) =>
      group.digits.length
    );
    const separators = new Set(
      groups.slice(start, end).map((group) => group.separator),
    );
    if (
      digits.length >= 13 && separators.size <= 1 && isCardGrouping(lengths) &&
      passesLuhn(digits)
    ) {
      return end;
    }
  }
  return undefined;
};

/**
 * Helper for {@link cardNumbersIn}: the kind of a separator, which white space
 * around a dot, slash or dash does not change, so that a number written with
 * one more space, or a non-breaking one, between two groups is still one.
 */
const separatorKind = (separator: string): string => {
  const mark = separator.replace(/\uff0e/g, ".").replace(/\uff0f/g, "/")
    .replace(
      /[\s\u200b-\u200d\u2060]/g,
      "",
    );
  return separator === ""
    ? ""
    : mark === ""
    ? " "
    : /^[\u2010-\u2015\u2212\uff0d-]+$/.test(mark)
    ? "-"
    : mark;
};

/** Words that name a payment card number by its last four digits alone. */
export const describeCardNumber = (digits: string): string =>
  `the payment card number the person wrote, ending ${digits.slice(-4)}`;

/**
 * `text` as a copy of the person's words that a model may later read is
 * stored: each payment card number in it replaced by its
 * {@link describeCardNumber description}, in brackets, which names no handle,
 * since nothing but the run that minted one resolves it.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const describeCardNumbers = (text: string): string =>
  replaceCardNumbers(text, (digits) => `[${describeCardNumber(digits)}]`);

/**
 * Which fields of a record are stored as they are, by a field's name and what
 * it holds: `true` for one kept whole, the names of any fields within it
 * included, and for any other the rule for the fields of what it holds. Each
 * element of an array is stored by the array's rule.
 */
export type KeptFields = (field: string, held: unknown) => true | KeptFields;

/** The rule that keeps no field. */
export const NO_KEPT_FIELDS: KeptFields = () => NO_KEPT_FIELDS;

/** The names of fields that hold an identifier, whatever it looks like. */
const IDENTIFIER_FIELD =
  /^(?:id|ref|token|path|cwd|browsingScope|browsingRun|harnessHomeIdentity)$/;

/** The ends of the names of other fields that hold an identifier. */
const IDENTIFIER_FIELD_END = /(?:_id|Id|Ids|Ref|Key|Digest|Path|Dir|Root)$/;

/**
 * Whether `held`, the value of a record's `field`, is an identifier that code
 * chose or a host gave: an id, a reference, a token, a digest, a key or a
 * path, whose reader needs it exactly as it was. One may be shaped like a
 * payment card number, such as a run's id in digits alone. Where only the end
 * of the field's name says so, a value with white space in it is taken for
 * words.
 */
export const holdsIdentifier = (field: string, held: unknown): boolean =>
  IDENTIFIER_FIELD.test(field) ||
  (IDENTIFIER_FIELD_END.test(field) && isUnspaced(held));

/**
 * Helper for {@link holdsIdentifier}: whether no string in what JSON holds of
 * `held` has white space in it, or a zero-width space or joiner.
 */
const isUnspaced = (held: unknown): boolean =>
  typeof held === "string"
    ? !/[\s\u200b-\u200d\u2060]/.test(held)
    : Array.isArray(held)
    ? held.every(isUnspaced)
    : !isObjectNotArray(held)
    ? true
    : typeof held.toJSON === "function"
    ? isUnspaced(held.toJSON())
    : Object.values(held).every(isUnspaced);

/**
 * `value` as it is stored as JSON: each payment card number described, in
 * every string it holds and every name of a field, at any depth, but in the
 * fields `kept` keeps. An object that says with `toJSON()` what JSON holds of
 * it is described as that.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const describedAsStored = (
  value: unknown,
  kept: KeptFields = NO_KEPT_FIELDS,
): unknown =>
  typeof value === "string"
    ? describeCardNumbers(value)
    : Array.isArray(value)
    ? value.map((held) => describedAsStored(held, kept))
    : !isObjectNotArray(value)
    ? value
    : typeof value.toJSON === "function"
    ? describedAsStored(value.toJSON(), kept)
    : describedRecordOf(value, kept);

/**
 * Like {@link describedAsStored}, for a record. Two names that are described
 * by the same words are told apart by a number after the second.
 */
export const describedRecordOf = (
  record: Readonly<Record<string, unknown>>,
  kept: KeptFields,
): Record<string, unknown> => {
  const names = new Set(
    Object.keys(record).filter((field) => cardNumbersIn(field).length === 0),
  );
  return Object.fromEntries(
    Object.entries(record).map(([field, held]) => {
      const described = describeCardNumbers(field);
      let name = described;
      if (described !== field) {
        for (let copy = 2; names.has(name); copy++) {
          name = `${described} (${copy})`;
        }
        names.add(name);
      }
      const within = kept(field, held);
      return [name, within === true ? held : describedAsStored(held, within)];
    }),
  );
};

/**
 * `text` with each payment card number in it replaced by what `replace`
 * returns for its digits.
 */
export const replaceCardNumbers = (
  text: string,
  replace: (digits: string) => string,
): string => {
  let replaced = "";
  let from = 0;
  for (const { digits, start, end } of cardNumbersIn(text)) {
    replaced += text.slice(from, start) + replace(digits);
    from = end;
  }
  return replaced + text.slice(from);
};

/**
 * Helper for {@link cardNumbersIn}: whether groups of `lengths` digits are
 * grouped as cards print their numbers.
 */
const isCardGrouping = (lengths: readonly number[]): boolean =>
  lengths.length === 1 ||
  (lengths.slice(0, -1).every((length) => length === 4) &&
    lengths[lengths.length - 1] <= 4) ||
  (lengths.length === 3 && lengths[0] === 4 && lengths[1] === 6 &&
    (lengths[2] === 4 || lengths[2] === 5));

/** Helper for {@link cardNumbersIn}, which writes digits in ASCII. */
const asciiDigits = (digits: string): string =>
  digits.replace(
    /[\uff10-\uff19]/g,
    (digit) => String.fromCharCode(digit.charCodeAt(0) - 0xff10 + 0x30),
  );

/** Helper for {@link cardNumbersIn}: whether `digits` pass the Luhn check. */
const passesLuhn = (digits: string): boolean => {
  let sum = 0;
  for (let index = 0; index < digits.length; index++) {
    const digit = Number(digits[digits.length - 1 - index]);
    sum += index % 2 === 0 ? digit : digit * 2 - (digit > 4 ? 9 : 0);
  }
  return sum % 10 === 0;
};
