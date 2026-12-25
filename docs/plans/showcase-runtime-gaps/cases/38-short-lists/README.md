# Reduced patterns for slow presses

Each page has the buttons "One" and "Two", which choose a number that belongs to the tab or person. Press them in Chrome and
look whether the text changes before the server's first message. Results at `e9e0837d5d`, four presses each. The pages are
ordinary instances, not roots of a space.

| Pattern | What it has | Change |
| - | - | - |
| `r1` | only the number | waits, 25 to 70 ms |
| `r2` | `r1` with a title | waits |
| `r3` | `r1` with a list | waits |
| `r4` | a child pattern for each row, with the row's values and the number | **at once**, 4 to 21 ms, answer after 17 to 144 ms |
| `r5` | the action is given to a child | waits |
| `r6` | a stored number, not one of the person | waits |
| `r9` | `r4` and another child that gets the whole list | waits |
| `r10` | `r4` with the action given to a child | waits |
| `r11` | `r4`, where the child opens a section | **at once**, 6 to 15 ms |

Item 38 is for `r1` to `r3`, item 39 for `r5`, `r9` and `r10`, and step 2 of labs#11304 for `r6`.
