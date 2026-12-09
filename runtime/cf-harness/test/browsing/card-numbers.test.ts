import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  cardNumbersIn,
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
});
