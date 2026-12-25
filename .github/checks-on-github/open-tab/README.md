# A tab that stays open while the program changes

`open_tab.ts` starts one deployment, first with an older `cf` and then with a
newer one, on the same folder and port. A browser tab stays open during the
change. The check then does the same in the other direction, as at a rollback.

```sh
deno run -A open_tab.ts OLD NEW DIR
```

- `OLD` and `NEW` are two `cf` programs with the page built in, as they are
  published. A plain `cargo build` has no page, and the check says so.
- `DIR` must not exist. It holds the deployment and the logs.
- Chrome is the program that `CHROME_PATH` names, or the installed one
  (`/opt/google/chrome/chrome` on Linux).
- It needs Deno, and `playwright-core` 1.66.1 from npm. The seven files of this
  folder have to stay together.

It prints one line for each comparison. The last line is `== RESULT: no fault`
with exit code 0, or `== RESULT: n faults` with exit code 1. A run without a
fault takes one to three minutes. After a fault each condition waits up to its
deadline, so a run can take several minutes. It ends after 15 minutes at the
latest.

## What it does

In each direction it presses every button once before the change of program and
once after it, in the tab that stays open:

| Button                          | What it tests                                        |
| ------------------------------- | ---------------------------------------------------- |
| Press here                      | a value of this tab (`PerSession`)                   |
| Keep the value of this tab      | a handler that reads this value and stores it        |
| Add to the other instance       | a verb of another instance                           |
| Repair the card, Break the card | another instance shown on the page, whose view fails |
| Add a row, Remove row n         | a list whose rows are drawn by a part                |

After each press it compares the visible text of the tab with a page opened just
then in another browser profile, and both with the expected values. `cf read`
has to return the same values. The value of the tab itself is compared alone.

The card fails while the program changes.

A second tab shows `part.tsx`, a page with a sub-pattern that fails after the
change. Some releases refuse such a page, and others lose only the place of the
sub-pattern. If pages opened with both programs lose only the place, a
difference between the tab and a new page is a fault. Otherwise it is printed as
`info`.

A third tab shows `lines.tsx`, whose handlers add to a list of the tab and store
it. One line depends on a stored value. The check first finds out whether each
program keeps such a line when the page and the server are both its own. The
open tab has to get it with the other program only if both keep it, and
otherwise has to keep the lines that it can make itself, without a message. The
check leaves this page out if `OLD` cannot save it, and says so.

The output says for each direction whether the tab was kept or RELOADED. If the
shell reloads the tab, the steps after it say nothing about an old tab, and the
result can still be `no fault`. Read the lines that begin with `== OLD to NEW`
and `== NEW to OLD`. An `info` line says when both programs have the same
browser files. Such a pair tests only the change of the server.

If `OLD` does not start on the store that `NEW` left, that is a fault, and the
way back is not checked.

## To see that it notices a fault

- `--break=frames` drops what the second program sends to a tab after it
  connected again. The run has to fail.
- `--break=text` adds a word to one row in the open tab. The run has to fail,
  and only in the lines `the open tab shows the same text`.
- `--break=reload` reloads the tab. The run has no fault, and says RELOADED.
- `--strict-part` treats a difference on the page with the sub-pattern as a
  fault in any case. The run has to fail with programs that refuse such a page.

## Logs in `DIR`

`1-OLD.log`, `2-NEW.log` and `3-OLD.log` are the logs of the servers.
`tab-of-*.log` and `part-of-*.log` list what the open tabs received and sent,
with the time, the kind and the size of each message, and the errors of the
page.

## What it does not cover

- A press while no server runs, or before the tab has connected again.
- Patterns that `NEW` saved. `OLD` saves all patterns of this check. Only the
  person's home gets patterns of `NEW`, which it installs by itself.
- Text editors, files, drafts, `PerUser` values, private values, and a list that
  is long enough to arrive in parts.
- Several spaces, several people, and an instance of another space.
- Looks, focus and scroll position. Only the visible text is compared.
- Safari and Firefox.
- A tab that was open during more than one change of program.
