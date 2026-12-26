# Compact 10-tag POS model

Pure-Rust orthographic `Tok2Vec` `W8A8` model (`PP10` v1) embedded by `crates/herdr-shell/src/fork_words/mod.rs`.

| Field | Value |
|---|---|
| Architecture | 5 hash-embedding tables (`[4500, 500, 1500, 1000, 500]`, width 48) + 4 residual maxout/layernorm layers (`P=3`) + 10-tag head |
| Tags | `PLAIN`, `NOUN`, `VERB_ACTION`, `VERB_BE`, `VERB_AUX`, `VERB_CONTRACTED`, `ADJ`, `ADV`, `CONJ`, `PREP` |
| Quantization | Row-wise `int8` weights with `f16` scales, dynamic `int8` activations (`W8A8`) |
| Training corpus | Universal Dependencies English-EWT (`UD_English-EWT`, CC-BY-SA-4.0; `licenses/ud-english-ewt.txt`, `licenses/CC-BY-SA-4.0.txt`) |
| Hash/symbol table | Adapted from `misaki-rs` / spaCy `StringStore` and `MurmurHash3_x86_128_uint64` (MIT; `licenses/misaki-rs.txt`) |
| File | `prose_pos_10t_i8.bin`, 502348 bytes |
| sha256 | `fba8bc1f1256cd02727c0114491b33cbdba6390852f1dc1685e397fc6cfa8ba5` |
