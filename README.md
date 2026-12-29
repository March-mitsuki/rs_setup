# rs_setup

[English](README.md) | [中文](README.zh.md)

Build native installers in Rust: a transactional install engine with an optional ready-made shell.

> **Early development.** Installing, upgrading, uninstalling and packaging work on Windows and macOS, but the API will still change and no released app has used it yet.
> See [ARCHITECTURE.md](ARCHITECTURE.md) for the design and [ROADMAP.md](ROADMAP.md) for what works so far.

- **Your own UI, or none**: call `detect`, `plan` and `execute` yourself.
- **The ready-made shell**: enable the `shell` feature and combine ready-made pages with functions that draw into an `egui::Ui`.

**The install directory is replaced as a whole.** Upgrading, repairing and uninstalling delete everything in it, so your app has to keep its data elsewhere. See [the details](ARCHITECTURE.md#replacing-the-whole-directory).

Windows and macOS come first. Debian and Ubuntu are planned.

## Try it

```sh
cargo run -p demo
```

Run like this, the demo only writes inside `examples/demo/sandbox`.

To package it as a real installer, which ends up in `target/package`:

```sh
cargo run -p demo --bin package
```

## Test

```sh
cargo test --workspace --all-features
```

CI runs on Windows only, so run this on macOS before pushing.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the code conventions.

## License

Licensed under either of [Apache License 2.0](LICENSE_APACHE) or [MIT](LICENSE_MIT), at your option.
