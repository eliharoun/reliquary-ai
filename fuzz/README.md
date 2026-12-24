# Parser tests

Install Rust nightly and cargo-fuzz 0.13.2. From the project root, fetch the
locked development dependencies and audit the separate harness graph.

```sh
cargo fetch --manifest-path fuzz/Cargo.toml --locked
cargo deny --manifest-path fuzz/Cargo.toml --config fuzz/deny.toml check
sh fuzz/run.sh gguf
```

Repeat for safetensors, record, sums and index. Each invocation starts with
a valid seed, uses libFuzzer and the default address sanitiser, and runs for
at least 301 seconds unless a finding or resource limit stops it. The index
seed is generated with the pinned encoder. Keep artifacts private. Reproduce
a failure with cargo +nightly fuzz run followed by the target and artifact
path. Add a minimal regression case before fixing a finding.

The separate deterministic smoke test is still available through
`cargo run --manifest-path fuzz/Cargo.toml --example mutation --release --locked -- gguf`.
The NCSA exception is limited to libfuzzer-sys 0.4.13 in fuzz/deny.toml.
