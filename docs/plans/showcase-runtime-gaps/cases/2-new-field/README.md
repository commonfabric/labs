# Item 2: a new field stops the buttons

Seen on main `cdacc08e42` for all three scopes, and on `7044af10a1` for `PerSpace`.

1. Install the first version with `cf save … --first` and `cf instantiate … --root`. Send `add` with `{"by": 1}`: `committed`.
2. Save the second version over the running instance with `cf save … --update-lock` and the first version's lock: `committed`.
3. Send `add` again, as three people: `rejected`, `not-found`, for the owner too. It stays so after minutes, after a restart, and after saving the second version once more. A new instance of the second version works.

| Second version | `add` afterwards |
| - | - |
| other arithmetic in the handler, no new field | committed |
| a new `PerSpace` field, written by `add` | not-found |
| the same, also shown in the view | not-found |
| a new `PerSession` field, written by `add` | not-found |
| a new `PerUser` field, written by `add` | not-found |

The instance was made with `cf instantiate --root` and no bindings. labs#10898 repairs this symptom for exactly that case, and says that other instances were not affected. Run the steps on that branch first, for a root and for an instance that is not one.

`one/` is the first version. Each `two-…/` is a second version.
