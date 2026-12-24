---
via: defuddle
title: harbour/soundings: Turn lead-line logs into charts
---

# harbour/soundings: Turn lead-line logs into charts

## soundings

Turn lead-line logs into charts. A lead line tells you the depth where you drop it and nothing about the rock two metres to the left, so the crew learned to work in tight parallel runs.

## Install

```
cargo install soundings
soundings chart --datum 0.4 log.csv
```

## Options

| Flag | Default | Meaning |
| --- | --- | --- |
| `--datum` | 0 | Metres taken off each reading |
| `--grid` | 10 | Spacing between runs, in metres |

By March the soundings covered the whole channel. The chart drawn from them stayed in use for forty years, corrections and all.

The modern survey takes an afternoon. It is far more precise, and it still begins by asking the pilots where they would rather not go.
