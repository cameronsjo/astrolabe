---
via: defuddle
title: Readings - The Soundings Book
---

# Readings - The Soundings Book

## Readings

A lead line tells you the depth where you drop it and nothing about the rock two metres to the left, so the crew learned to work in tight parallel runs.

```rust
fn depth(reading: f64, datum: f64) -> f64 {
    reading - datum // metres
}
```

Call `depth` once per row; a generic such as `Vec<f64>` holds the result.

> [!note] Note
> Note
> 
> A reading marked with a cross is a guess.

## File format

```toml
[station]
name = "north pier"
datum = 0.4
```

name

What the keeper calls it.

datum

Metres taken off each reading.

Tides were read from a painted board on the north pier. When ice covered the board, the keeper guessed, and the guesses are marked in the log with a small cross.

By March the soundings covered the whole channel. The chart drawn from them stayed in use for forty years, corrections and all.

Later crews added buoys, then lights, then a radio mast, and each change moved the safe line a little further from the old one.
