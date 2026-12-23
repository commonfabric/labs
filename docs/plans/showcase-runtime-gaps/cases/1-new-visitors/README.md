# Item 1: new visitors are refused

Seen on main `7044af10a1` and `cdacc08e42`, on a Mac under heavy load. People open the page of one new instance that everyone may read and write, one after another, each with a new key. Refused people see "Pattern subscription refused", also after a reload and a restart of the server. The server log says `Execution refused phase=delivery step=execution plan=unknown view=… error=Missing`.

| State of the pattern | Visitors | Refused |
| - | - | - |
| only `PerSpace` values | 3, twice | none |
| plus one `PerSession` value | 3 | none |
| plus one `PerUser` value with a default, not even shown (`main.tsx`) | 3 | 2nd and 3rd |
| `PerSpace` values and a profile wish, no `PerUser` value (`profile-wish/`) | 5 | all, with a profile or without |
| `PerSpace` rows that the reader finds by `who === viewer` | 3 | none |

- Refused people stay refused: 8 of 8 reloads for one, 6 of 6 for another.
- With `main.tsx`, somebody who stores a `PerUser` value with `cf call` is let in from then on.
- Twice a refused person got in after somebody else had opened or left the page.
- Two other patterns with `PerUser` values let two new visitors in. In both, somebody had already stored such values.
- The place in the server was not found. `Missing` is a `Refusal` that `exec_core/projection.rs` can return for inputs that are not there. That is from reading only.
