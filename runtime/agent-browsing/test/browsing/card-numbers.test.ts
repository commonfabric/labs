import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  cardNumbersIn,
  describeCardNumbers,
  describedAsStored,
  holdsIdentifier,
  type KeptFields,
  NO_KEPT_FIELDS,
  replaceCardNumbers,
} from "../../src/browsing/card-numbers.ts";

describe("card-numbers", () => {
  describe("cardNumbersIn()", () => {
    it("returns each card number written with white space, dots, slashes, hyphens, dashes or minus signs between its groups, or none", () => {
      for (
        const written of [
          "4111111111111111",
          "4111 1111 1111 1111",
          "4111-1111-1111-1111",
          "4111.1111.1111.1111",
          "4111/1111/1111/1111",
          "4111／1111／1111／1111",
          "4111．1111．1111．1111",
          "4111．1111.1111．1111",
          "4111－1111－1111－1111",
          "4111\n1111\n1111\n1111",
          "4111 - 1111 - 1111 - 1111",
          "4111–1111–1111–1111",
          "4111−1111−1111−1111",
          "4111\u00a01111\u00a01111\u00a01111",
          "4111 1111  1111\u00a01111",
          "4111 - 1111 -1111 - 1111",
          "4111\u20601111\u20601111\u20601111",
        ]
      ) {
        expect([written, cardNumbersIn(`pay with ${written}, thanks`)])
          .toEqual([written, [{
            digits: "4111111111111111",
            start: 9,
            end: 9 + written.length,
          }]]);
      }
    });

    it("returns numbers of every major network, grouped as each prints them, in fullwidth digits too, and one that follows other digits in its run or has its security code after it", () => {
      expect(
        cardNumbersIn(
          "amex 378282246310005 or 3782 822463 10005, mastercard \uff15\uff15\uff15\uff15 \uff15\uff15\uff15\uff15 \uff15\uff15\uff15\uff15 \uff14\uff14\uff14\uff14",
        ).map(({ digits }) => digits),
      ).toEqual(["378282246310005", "378282246310005", "5555555555554444"]);
      expect(cardNumbersIn("size 10 4111 1111 1111 1111 123")).toEqual([{
        digits: "4111111111111111",
        start: 8,
        end: 27,
      }]);
    });

    it("returns a card number whole when a number written just before it would pass the Luhn check with its first groups", () => {
      // 20555555555555 passes the Luhn check, as 5555555555554444 does.

      expect(cardNumbersIn("size 20 5555 5555 5555 4444")).toEqual([{
        digits: "5555555555554444",
        start: 8,
        end: 27,
      }]);
      expect(
        cardNumbersIn("4111 1111 1111 1111 5555 5555 5555 4444").map((
          { digits },
        ) => digits),
      ).toEqual(["4111111111111111", "5555555555554444"]);
      expect(cardNumbersIn("room 6 4111 1111 1111 1111")).toEqual([{
        digits: "4111111111111111",
        start: 7,
        end: 26,
      }]);
    });

    it("returns nothing for a number of a card's length that fails the Luhn check or starts with no card network's digit, nor for a shorter one, nor inside a longer unbroken one", () => {
      for (
        const written of [
          "order 1234567812345678",
          "order 1234-5678-1234-5678",
          "order 114-2948571-6619302",
          "a 1 000 000 000 000 000 dollar coin",
          "flight 4111 1111 1111",
          "tracking 94001118992231974284900",
          "on 2026-12-03 at 10:30",
          "hotel 2026-03-05 2026-12-31",
          "prices 24.99 18.50 39.95 12.00",
          "call 415 555 2671 650 555 1234",
          "4111 1111-1111 1111",
          "4111.1111/1111.1111",
        ]
      ) {
        expect([written, cardNumbersIn(written)]).toEqual([written, []]);
      }
    });

    it("returns nothing for digits with a letter or digit just before or after them, as in a digest, and a card number with neither", () => {
      // The SHA-256 digest of "receipt 1443" holds 41510699825715689, which
      // passes the Luhn check, between the letters f and a.

      const digest =
        "c3735d86f55b599c3e1979c95b6a622f41510699825715689aaef8455fbc0daa";

      expect(cardNumbersIn(digest)).toEqual([]);
      expect(cardNumbersIn("id x4111111111111111 or 4111111111111111z"))
        .toEqual([]);
      expect(cardNumbersIn("f 41510699825715689 a")).toEqual([{
        digits: "41510699825715689",
        start: 2,
        end: 19,
      }]);
    });

    it("returns a number written against Chinese, Japanese or Korean words, in ASCII or fullwidth digits", () => {
      expect(
        [
          "卡号4111111111111111",
          "番号４１１１１１１１１１１１１１１１",
          "카드번호 4111111111111111로",
          "カード4111 1111 1111 1111で払って",
        ].map((written) => cardNumbersIn(written)),
      ).toEqual([
        [{ digits: "4111111111111111", start: 2, end: 18 }],
        [{ digits: "4111111111111111", start: 2, end: 18 }],
        [{ digits: "4111111111111111", start: 5, end: 21 }],
        [{ digits: "4111111111111111", start: 3, end: 22 }],
      ]);
    });
  });

  describe("describedAsStored()", () => {
    const DESCRIBED = "[the payment card number the person wrote, ending 1111]";

    it("returns the value with each card number described in every string and field name at any depth, and other strings, names and values as they are", () => {
      const value = {
        "4111111111111111": [{ text: "pay with 4111 1111 1111 1111" }],
        turn: 4111111111111111,
        order: "order 1234 5678",
        at: new Date(0),
        absent: undefined,
        none: null,
      };

      expect(describedAsStored(value)).toEqual({
        [DESCRIBED]: [{ text: `pay with ${DESCRIBED}` }],
        turn: 4111111111111111,
        order: "order 1234 5678",
        at: "1970-01-01T00:00:00.000Z",
        absent: undefined,
        none: null,
      });
      expect(value).toHaveProperty("4111111111111111");
    });

    it("keeps every field of a record whose names are described by the same words, or are already those words", () => {
      // Two card numbers that end in the same four digits.
      const held = describedAsStored({
        "4111 1111 1111 1111": "first",
        "4242 4242 0004 1111": "second",
        [DESCRIBED]: "third",
      });

      expect(held).toEqual({
        [`${DESCRIBED} (2)`]: "first",
        [`${DESCRIBED} (3)`]: "second",
        [DESCRIBED]: "third",
      });
      expect(describedAsStored(held)).toEqual(held);
    });

    it("keeps as written the fields a rule keeps, the names within them included, and describes what else the same names hold", () => {
      const kept: KeptFields = (field) =>
        field === "id" ? true : field === "list" ? kept : NO_KEPT_FIELDS;
      const id = "4111111111111111";

      expect(
        describedAsStored({
          id: { [id]: id },
          list: [{ id, text: id }],
          other: { id },
        }, kept),
      ).toEqual({
        id: { [id]: id },
        list: [{ id, text: DESCRIBED }],
        other: { id: DESCRIBED },
      });
    });
  });

  describe("holdsIdentifier()", () => {
    it("returns `true` for an unspaced value of a field that names an id, a reference, a key, a digest or a path, and `false` for a field that names words", () => {
      for (
        const field of [
          "id",
          "runId",
          "toolCallIds",
          "call_id",
          "runRef",
          "proposalDigest",
          "ownerKey",
          "artifactPath",
          "artifactRoot",
          "currentDir",
        ]
      ) {
        expect(holdsIdentifier(field, "4111111111111111")).toBe(true);
      }
      for (
        const field of ["text", "content", "task", "valid", "paid", "monkey"]
      ) {
        expect(holdsIdentifier(field, "4111111111111111")).toBe(false);
      }
    });

    it("returns `false` for words under a name that only ends as an identifier's does, at any depth", () => {
      const words = "pay with 4111111111111111";

      expect(holdsIdentifier("customerRef", words)).toBe(false);
      expect(holdsIdentifier("browsingScope", words)).toBe(true);
      expect(holdsIdentifier("toolCallIds", ["a-1", "a-2"])).toBe(true);
      expect(holdsIdentifier("toolCallIds", ["a-1", words])).toBe(false);
      expect(holdsIdentifier("runRef", { runId: "a-1", depth: 1 })).toBe(true);
      expect(holdsIdentifier("runRef", { runId: "a-1", note: words }))
        .toBe(false);
      expect(holdsIdentifier("runRef", { toJSON: () => words })).toBe(false);
      expect(holdsIdentifier("runRef", { toJSON: () => "a-1" })).toBe(true);
      // A zero-width space may stand between the digits of a card number.
      expect(
        holdsIdentifier("customerRef", "4111\u200b1111\u200b1111\u200b1111"),
      )
        .toBe(false);
    });
  });

  describe("replaceCardNumbers()", () => {
    it("returns the words with each card number replaced, and the rest as written", () => {
      expect(
        replaceCardNumbers(
          "use 4111 1111 1111 1111 or 5555-5555-5555-4444, exp 12/29",
          (digits) => `<${digits.slice(-4)}>`,
        ),
      ).toBe("use <1111> or <4444>, exp 12/29");
      expect(replaceCardNumbers("buy 2 pairs, size 10", () => "<card>"))
        .toBe("buy 2 pairs, size 10");
    });
  });

  describe("describeCardNumbers()", () => {
    it("replaces each card number by words that show only its last four digits, and leaves other numbers and its own words as they are", () => {
      const described = describeCardNumbers(
        "pay with 4111 1111 1111 1111, exp 12/29, order 1234567",
      );

      expect(described).toBe(
        "pay with [the payment card number the person wrote, ending 1111], exp 12/29, order 1234567",
      );
      expect(describeCardNumbers(described)).toBe(described);
      expect(describeCardNumbers("call 415 555 0100")).toBe(
        "call 415 555 0100",
      );
    });
  });
});
