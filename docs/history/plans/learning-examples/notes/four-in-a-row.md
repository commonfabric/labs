---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from checking the practice pattern four-in-a-row

### A button that becomes `disabled` loses the focus of the keyboard

Kind: surprise. Severity: cosmetic. Checked: run, four times.

Somebody reaches "Column 3" with Tab and presses Enter. The button becomes
`disabled` until the other player has moved, and the focus is on no control any
more. When the button is enabled again, the focus does not come back, and Enter
does nothing. The next Tab goes to the button after it, "Column 4". So a person
who plays with the keyboard needs Tab or Shift+Tab before each move.

A button that stays enabled and lets the handler refuse the press would keep the
focus, but then the second press of a double click shows a message of refusal.

### `agent-browser press Enter` can close a page with a flood of keys

Kind: test tool. Severity: misleads. Checked: run, seen twice.

After `press Enter` and `press Tab`, a listener in the page counted `keydown`
events without an end and without a `keyup`, and a column was chosen that nobody
had pressed. The page then said "Row client delivery backlog exceeded" and was
empty until a reload. It did not happen after each Enter.

Keys sent over CDP as a keyboard sends them, with Enter held for two seconds and
30 repeats in a second, gave one click for each hold, and the page stayed. So
this message after `press Enter` does not prove a fault of the page.
