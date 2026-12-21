# Wild / Main-Examples Recreation

These eight Tier 3 exercises adapt patterns from Labs `origin/main` at
`886fa7fce52b4e1305510b7659e81a51cf524ac5`. Each exercise sets its own rules.
The source paths below are relative to `patterns/` and stay outside the builder
workspace.

| Exercise                                      | Source                                              | What the exercise tests                                                                |
| --------------------------------------------- | --------------------------------------------------- | -------------------------------------------------------------------------------------- |
| [Hidden fleets](tier3/d1-battleship.json)     | `showcase/battleship/`                              | A 6 × 6 match with a private result suggestion and a separate public announcement      |
| [Ferry accounts](tier3/d2-fair-share.json)    | `examples/fair-share/`                              | Cent allocation, selected travelers and the fewest transfers for a three-person roster |
| [Lunch poll](tier3/d3-cozy-poll.json)         | `apps/cozy-poll/`                                   | One replaceable ballot per voter, veto ranking and owner-controlled closing            |
| [Crew streaks](tier3/d4-habit-streaks.json)   | `apps/habit-tracker/`                               | A seven-day shared log, yesterday’s streak before today’s check and private targets    |
| [Supper plan](tier3/d5-meal-shopping.json)    | `apps/meal-orchestrator/` and `apps/shopping-list/` | Repeated recipe references, quantities by unit and shared pantry checks                |
| [Studio pinboard](tier3/d6-cursor-board.json) | `examples/iframe-cursor-canvas/`                    | Transient pointers per session and durable positions after a drop                      |
| [Market topics](tier3/d7-topic-board.json)    | `apps/topics/`                                      | Numbered discussions and signed replies with added status and archive rules            |
| [Game wheel](tier3/d8-reward-wheel.json)      | `apps/reward-spinner/`                              | Cumulative weights, reproducible draws and a shared history across edits               |

Run from `crr/` to stage the suite without starting model calls.

```sh
python3 run_crr.py --dry-run \
  --curriculum diverse-specs --tier 3 --examples minimal
```

For comparisons keep the Labs checkout fixed and vary only `--examples`. Use
`full` for the curated set, `minimal` for the two counters or `none` for guides
alone. All three modes keep the evaluation separate.
