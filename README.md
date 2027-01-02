# rs_setup

[English](https://github.com/March-mitsuki/rs_setup/blob/main/README.md) | [中文](https://github.com/March-mitsuki/rs_setup/blob/main/README.zh.md)

Build native installers in Rust: a transactional install engine with an optional ready-made shell.

> **Early development.** Installing, upgrading, uninstalling and packaging work on Windows and macOS, but the API will still change and no released app has used it yet.
> See [ARCHITECTURE.md](https://github.com/March-mitsuki/rs_setup/blob/main/ARCHITECTURE.md) for the design and [ROADMAP.md](https://github.com/March-mitsuki/rs_setup/blob/main/ROADMAP.md) for what comes next.

- **Your own UI, or none**: call `detect`, `plan` and `execute` yourself.
- **Installing and upgrading over the network**: enable the `fetch` feature. One packaging run makes an offline installer, an online one and the update files, and users only download what is missing.
- **Apps that update themselves or manage others**: an app can fetch its own update while it runs, and install many versions of something side by side, also from a `.tar.gz` that someone else published (the `archive` feature).
- **The ready-made shell**: enable the `shell` feature and combine ready-made pages with functions that draw into an `egui::Ui`.

**The install directory is replaced as a whole.** Upgrading, repairing and uninstalling delete everything in it, so your app has to keep its data elsewhere. See [the details](https://github.com/March-mitsuki/rs_setup/blob/main/ARCHITECTURE.md#replacing-the-whole-directory).

Windows and macOS come first. Debian and Ubuntu are planned.

## Use it

```toml
[dependencies]
rs_setup = { version = "0.1", features = ["shell"] }
```

[The demo](https://github.com/March-mitsuki/rs_setup/tree/main/examples/demo) shows all of it: [its installer](https://github.com/March-mitsuki/rs_setup/blob/main/examples/demo/src/main.rs) and [the program that packages it](https://github.com/March-mitsuki/rs_setup/blob/main/examples/demo/src/bin/package.rs) with `rs_setup_bundle`. For online installers, delta updates and components, see [the SuperTuxKart example](https://github.com/March-mitsuki/rs_setup/tree/main/examples/supertuxkart). For a window of your own, apps that update themselves and several installations, see [the Python manager example](https://github.com/March-mitsuki/rs_setup/tree/main/examples/python_manager).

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
