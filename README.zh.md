# rs_setup

[English](README.md) | [中文](README.zh.md)

用 Rust 制作原生安装器：一个事务式安装引擎，加一个可选的现成外壳（shell）。

> **早期开发中。** 安装、升级、卸载和打包在 Windows 和 macOS 上都能用，但 API 还会变，也还没有在正式发布的应用上用过。
> 设计见 [ARCHITECTURE.zh.md](ARCHITECTURE.zh.md)，接下来要做的见 [ROADMAP.zh.md](ROADMAP.zh.md)。

- **自己做 UI，或者不要 UI**：直接调用 `detect`、`plan` 和 `execute`。
- **从网络安装和升级**：启用 `fetch` feature。打包时一次生成离线包、在线包和更新文件，用户只下载缺少的部分。
- **应用更新自己，或者管理别的内容**：应用可以在运行时下载自己的新版，也可以并排安装很多个版本的内容，包括别人发布的 `.tar.gz`（启用 `archive` feature）。
- **使用现成的外壳**：启用 `shell` feature，把内置页面和你自己在 `egui::Ui` 上绘制的函数组合起来。

**安装目录会被整个替换。** 升级、修复和卸载都会删掉里面的所有东西，所以你的应用必须把数据写在别处。详见[整体替换](ARCHITECTURE.zh.md#整体替换)。

首先支持 Windows 和 macOS，之后计划支持 Debian 和 Ubuntu。

## 使用

```toml
[dependencies]
rs_setup = { version = "0.1", features = ["shell"] }
```

[demo](examples/demo) 展示了完整的用法：[它的安装器](examples/demo/src/main.rs)，以及用 `rs_setup_bundle` 编写的[打包程序](examples/demo/src/bin/package.rs)。在线安装、增量升级和组件见 [SuperTuxKart 示例](examples/supertuxkart/README.zh.md)，自己的安装器窗口、应用更新自己和管理多份安装见 [Python 管理器示例](examples/python_manager/README.zh.md)。

## 试一试

克隆[这个仓库](https://github.com/March-mitsuki/rs_setup)后运行：

```sh
cargo run -p demo
```

这样运行的 demo 只会写入 `examples/demo/sandbox`。

把它打包成真正的安装器，产物在 `target/package`：

```sh
cargo run -p demo --bin package
```

## 测试

```sh
cargo test --workspace --all-features
```

CI 只跑 Windows，所以 push 前请在 macOS 上运行这条命令。

代码规范见 [CONTRIBUTING.zh.md](CONTRIBUTING.zh.md)。

## 许可证

采用 [Apache License 2.0](LICENSE_APACHE) 或 [MIT](LICENSE_MIT) 许可，由你任选其一。
