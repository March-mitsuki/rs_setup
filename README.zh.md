# rs_setup

[English](README.md) | [中文](README.zh.md)

用 Rust 制作原生安装器：一个事务式安装引擎，加一个可选的现成外壳（shell）。

> **早期开发中。** 整体结构已经就位，但还不能真正安装任何东西。
> 设计和目前的进度见 [ARCHITECTURE.zh.md](ARCHITECTURE.zh.md)。

- **自己做 UI，或者不要 UI**：直接调用 `detect`、`plan` 和 `execute`。
- **使用现成的外壳**：启用 `shell` feature，把内置页面和你自己在 `egui::Ui` 上绘制的函数组合起来。

首先支持 Windows 和 macOS，之后计划支持 Debian 和 Ubuntu。

## 试一试

```sh
cargo run -p demo
```

demo 只会写入 `examples/demo/sandbox`。

## 测试

```sh
cargo test --workspace --all-features
```

CI 只跑 Windows，所以 push 前请在 macOS 上运行这条命令。

代码规范见 [CONTRIBUTING.zh.md](CONTRIBUTING.zh.md)。

## 许可证

采用 [Apache License 2.0](LICENSE_APACHE) 或 [MIT](LICENSE_MIT) 许可，由你任选其一。
