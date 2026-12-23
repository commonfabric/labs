# A page that only uses an action of another instance

The two folders differ in one place. The view in `reads` shows a value of the board next to the button. The view in
`action-only` shows only the button. The boards are the same.

1. In one space that everybody may write in, save and instantiate `board.tsx` and `view.tsx`, both from one folder.
2. `cf call VIEW/connect '{"board":"BOARD"}'`, with the full addresses.
3. As another person, open the view in the browser and press "Sign there".
4. Open the board.

| Folder | The view after the press | The board | `cf call BOARD/sign` |
| - | - | - | - |
| `reads` | "board says view" | `last view` | not run |
| `action-only` | "This action is not allowed by the space's policy." | `last none` | committed |

Run on `eaf2a5ecd3`. The server writes `Execution refused phase=event step=evaluate … error=HostError`. That the interface
names `last` makes no difference; the page has to show it. Three other boards, whose views also show only the button, are
refused in the same way: one adds a row with a text of the event, one adds a row with a fixed text, and one stores a field
without `PerSpace`.
