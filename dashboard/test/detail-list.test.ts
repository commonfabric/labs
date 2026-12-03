import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { detailList } from "../detail-list.ts";

describe("detailList()", () => {
  const NAMES = { subject: "Failing job details", focusKey: "jobs" };
  const ROW = { status: "bad", name: "labs · <lint>", detail: "3h ago" } as const;

  it("returns `undefined` for no rows", () => {
    expect(detailList([], NAMES)).toBeUndefined();
  });

  it("returns a list naming each row, escaped", () => {
    const html = detailList([ROW], NAMES);
    expect(html).toContain('aria-label="Failing job details"');
    expect(html).toContain('data-focus-key="jobs"');
    expect(html).toContain("labs · &lt;lint&gt;");
    expect(html).not.toContain("<lint>");
  });

  it("says that it scrolls only when it holds more than one row", () => {
    expect(detailList([ROW], NAMES)).not.toContain("scroll for more");
    expect(detailList([ROW, ROW], NAMES)).toContain("scroll for more");
  });

  it("links a row that has somewhere to link to, and no other", () => {
    expect(detailList([ROW], NAMES)).not.toContain("<a ");
    expect(detailList([{ ...ROW, href: "/ci?a&b" }], NAMES)).toContain(
      '<a href="/ci?a&amp;b"',
    );
  });
});
