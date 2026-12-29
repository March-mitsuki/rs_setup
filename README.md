# rs_setup

Build native installers in Rust: a transactional install engine with an optional egui window.

> **Early development.** The structure is in place, but nothing can be installed yet.
> See [ARCHITECTURE.md](ARCHITECTURE.md) for the design and what works so far.

- **Your own UI, or none**: call `detect`, `plan` and `execute` yourself.
- **The ready-made window**: enable the `egui` feature and combine ready-made pages with functions that draw into an `egui::Ui`.

Windows and macOS come first. Debian and Ubuntu are planned.

## Try it

```sh
cargo run -p demo
```

The demo only writes inside `examples/demo/sandbox`.

## Test

```sh
cargo test --workspace --all-features
```

CI runs on Windows only, so run this on macOS before pushing.
