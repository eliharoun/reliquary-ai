# Parser mutation tests

From the project root, run the following after fetching the locked dependencies.

```sh
cargo deny --manifest-path fuzz/Cargo.toml --config deny.toml check
cargo build --manifest-path fuzz/Cargo.toml --release --offline --locked
fuzz/target/release/parser-fuzz index
fuzz/target/release/parser-fuzz safetensors
fuzz/target/release/parser-fuzz gguf
fuzz/target/release/parser-fuzz record
fuzz/target/release/parser-fuzz sums
```

Each run mutates a synthetic seed for 301 seconds. The index seed is an
empty file to which the codec appends a valid index for one zero byte.
The model seeds are tiny files containing zero-valued weights. Unit tests
check that the unmodified seeds reach the tensor data boundary.

The harness starts at seed 42, then flips bits, inserts bytes, truncates
and resizes. An uncaught panic fails the run. Reproduce with the same
binary and argument. Add a minimal reproduction and a regression test
for each finding. This smoke test has no coverage feedback or sanitiser.
The cargo-fuzz dependency review remains open in docs/STATUS.md.
