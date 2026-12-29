# Contributing

[English](CONTRIBUTING.md) | [中文](CONTRIBUTING.zh.md)

Read [ARCHITECTURE.md](ARCHITECTURE.md) first. It says what each crate does, which rules the engine follows, and what the first version leaves out.

## Naming

Use underscores, not hyphens, in the names we choose: crates, features, directories, files, branches and CI keys.

```text
rs_setup_shell      not  rs-setup-shell
LICENSE_APACHE      not  LICENSE-APACHE
```

Hyphens are fine in command-line options, such as `--wait-pid`. Elsewhere, use one only where something outside this repository calls for it:

- names that others chose, such as the `sys-locale` crate, `dev-dependencies` or `runs-on`
- formats that do not allow underscores, such as macOS bundle ids and language tags

The ready-made installer window is called the **shell** everywhere: `rs_setup_shell`, the `shell` feature and `rs_setup::shell`. Say `egui` only for the library itself.

## Code

- `rs_setup_core` never opens a window, asks the user anything or depends on a UI crate. Questions go through `Observer`.
- Put what means the same on every platform in the common API, and everything else under `os::windows` or `os::macos`.
- Return errors instead of panicking or only logging them. An entry point without an implementation returns `Error::NotImplemented`.
- Describe paths inside a payload with `RelPath`, never with a plain string.
- Comments explain what the code cannot: a reason, a constraint, a platform quirk.
- Every `unsafe` block has a `// SAFETY:` comment.
- Put dependency versions in the workspace `Cargo.toml`. Keep egui and eframe on the version egui_component supports.

## Documentation

Every document comes in two languages: English in `NAME.md` and Chinese in `NAME.zh.md`. Change both in the same commit. Each links to the other at the top, and links to other documents stay in the same language.

Code comments are in English.

## Tests

- Do not mock the file system. Use a temporary directory and pass it in through `Locations`.
- Tests must not touch the real applications directory, registry or home directory. The full run in CI is the only exception.

CI runs on Windows only, so run these on macOS before pushing:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

To catch Windows compile errors early:

```sh
rustup target add x86_64-pc-windows-gnu
cargo check --workspace --all-features --target x86_64-pc-windows-gnu
```

## License

Unless you say otherwise, anything you contribute is licensed under both Apache-2.0 and MIT, as the project is, without additional terms.
