# A required wish in the root of a space

`main.tsx` has a required wish and `optional/main.tsx` the same wish with `?`. Nothing offers `fruit`.

```sh
stage=$(cf create | jq -r .address)
lineage=$(cf save "$stage" main.tsx --first --lock a.lock | jq -r .lineage)
cf instantiate "$stage" "$lineage"          # not a root
space=$(cf create --root "$lineage" | jq -r .address)
cf save "$space" main.tsx --first --lock a.lock
cf instantiate "$space" "$lineage" --root   # the root
```

Seen on `main` at `cdacc08e42`:

| | Not a root | Root |
| - | - | - |
| Required | `committed` | `closing`, `restart`, on each try. The server logs `fenced: Row is missing a required top-level field` each time |
| Optional | `committed` | `committed` |

Each command also takes `--key FILE`, and `CF_SERVER` names your server.
