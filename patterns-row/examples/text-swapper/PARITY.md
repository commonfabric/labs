# Text Swapper test map

The
[original test](../../../patterns/examples/text-swapper/text-swapper.test.tsx)
has eight assertion steps. The [native cases](text-swapper.test.tsx) drive the
labels as buttons, and use the dialog heading as the editor's accessible name.

| Step | Case     | Check                                                                                                                                                                                                                                          |
| ---- | -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1–2  | `labels` | The initial labels are Hello and World, the dialog is closed, the draft is empty and Save is absent.                                                                                                                                           |
| 3    | `labels` | Press Swap and check both labels in their new positions.                                                                                                                                                                                       |
| 4–5  | `labels` | Open World on the left. Check the private snapshot. Another writer opens Edit Left Text and changes the shared label to Changed. Save the untouched snapshot, then check both labels, the closed dialog, the empty draft and the absent field. |
| 6–7  | `labels` | Repeat for Hello on the right through Edit Right Text. Check the saved pair, closed dialog and empty draft.                                                                                                                                    |
| 8    | `labels` | Open Hello again. Cancel after another writer renames it. Check that Changed survives, the dialog is closed, the draft is empty and the field is absent.                                                                                       |

The second writer supplies the external label changes through the same editor.
`access` sends the verbs directly, exercises blank and identical labels,
dismisses the dialog through its backdrop and checks all four reader refusals.

The row editor keeps its draft and the side in the session (LANG-57). `closed`
denotes an absent editing side (LANG-96–98). The two open controls pick a side
with a boolean. The close controls choose whether to commit. The registered
native elements form a conditional dialog because `<cf-modal />` produces
`[Type error] unregistered component` (LANG-52, LANG-55). The native runner
observes the draft through its session export, drives the bound field and checks
control absence. Direct element properties, focus management and layout lie
outside the runner (LIFE-81).
