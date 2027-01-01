# rs_setup

[English](https://github.com/March-mitsuki/rs_setup/blob/main/README.md) | [中文](https://github.com/March-mitsuki/rs_setup/blob/main/README.zh.md)

Build native installers in Rust: a transactional install engine with an optional ready-made shell.

> **Early development.** Installing, upgrading, uninstalling and packaging work on Windows and macOS, but the API will still change and no released app has used it yet.
> See [ARCHITECTURE.md](https://github.com/March-mitsuki/rs_setup/blob/main/ARCHITECTURE.md) for the design and [ROADMAP.md](https://github.com/March-mitsuki/rs_setup/blob/main/ROADMAP.md) for what comes next: online installers and delta updates.

- **Your own UI, or none**: call `detect`, `plan` and `execute` yourself.
- **The ready-made shell**: enable the `shell` feature and combine ready-made pages with functions that draw into an `egui::Ui`.

**The install directory is replaced as a whole.** Upgrading, repairing and uninstalling delete everything in it, so your app has to keep its data elsewhere. See [the details](https://github.com/March-mitsuki/rs_setup/blob/main/ARCHITECTURE.md#replacing-the-whole-directory).

Windows and macOS come first. Debian and Ubuntu are planned.

## Use it

```toml
[dependencies]
rs_setup = { version = "0.1", features = ["shell"] }
```

[The demo](https://github.com/March-mitsuki/rs_setup/tree/main/examples/demo) shows all of it: [its installer](https://github.com/March-mitsuki/rs_setup/blob/main/examples/demo/src/main.rs) and [the program that packages it](https://github.com/March-mitsuki/rs_setup/blob/main/examples/demo/src/bin/package.rs) with `rs_setup_bundle`.

## Try it

In a clone of [the repository](https://github.com/March-mitsuki/rs_setup):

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

See [CONTRIBUTING.md](https://github.com/March-mitsuki/rs_setup/blob/main/CONTRIBUTING.md) for the code conventions.

## License

Licensed under either of [Apache License 2.0](https://github.com/March-mitsuki/rs_setup/blob/main/LICENSE_APACHE) or [MIT](https://github.com/March-mitsuki/rs_setup/blob/main/LICENSE_MIT), at your option.
