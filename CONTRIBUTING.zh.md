# 贡献指南

[English](CONTRIBUTING.md) | [中文](CONTRIBUTING.zh.md)

请先读 [ARCHITECTURE.zh.md](ARCHITECTURE.zh.md)。里面说明了各个 crate 的职责、引擎遵守的规则，以及第一版不做什么。

## 命名

我们自己起的名字用下划线，不用连字符，包括 crate、feature、目录、文件、分支和 CI key。

```text
rs_setup_shell      而不是  rs-setup-shell
LICENSE_APACHE      而不是  LICENSE-APACHE
```

命令行参数可以用连字符，例如 `--wait-pid`。除此之外，只有仓库以外的东西要求时才用：

- 别人起的名字，例如 `sys-locale` crate、`dev-dependencies` 和 `runs-on`
- 不允许下划线的格式，例如 macOS 的 bundle id 和语言标签

现成的安装器窗口一律叫 **shell**（中文叫“外壳”）：`rs_setup_shell`、`shell` feature 和 `rs_setup::shell`。`egui` 只用来指那个库本身。

## 代码

- `rs_setup_core` 不打开窗口、不向用户提问，也不依赖任何 UI crate。需要提问时通过 `Observer`。
- 各平台语义一致的东西放在公共 API，其余放在 `os::windows` 或 `os::macos`。
- 出错时返回错误，不要 panic，也不要只写日志。还没实现的入口返回 `Error::NotImplemented`。
- payload 内的路径用 `RelPath` 表示，不用普通字符串。
- 注释只写代码表达不了的内容：原因、约束或平台的特殊行为。
- 每个 `unsafe` 块都要有 `// SAFETY:` 注释。
- 依赖版本统一写在 workspace 的 `Cargo.toml`。egui 和 eframe 的版本跟随 egui_component 所支持的版本。

## 文档

每份文档都有两种语言：英文是 `NAME.md`，中文是 `NAME.zh.md`。两份要在同一个 commit 里一起改。每份文档开头链接到另一种语言的版本，指向其他文档的链接保持同一种语言。

代码注释用英文。

## 测试

- 不 mock 文件系统。使用临时目录，通过 `Locations` 传入。
- 测试不能碰真实的应用目录、注册表或用户主目录。CI 上的完整流程是唯一的例外。

CI 只跑 Windows，所以 push 前请在 macOS 上运行：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

想提前发现 Windows 的编译错误，可以运行：

```sh
rustup target add x86_64-pc-windows-gnu
cargo check --workspace --all-features --target x86_64-pc-windows-gnu
```

## 许可证

除非你另行说明，你贡献的内容和本项目一样，同时采用 Apache-2.0 和 MIT 许可，不附加其他条款。
