# Python 管理器示例

[English](README.md) | [中文](README.zh.md)

一个有窗口的小应用，并排安装多个版本的 Python，以及它自己的安装器。这个示例用来测试管理多份安装、应用更新自己、deeplink，以及别人发布的压缩包。

它只管装了哪些版本，不管用哪个版本：没有默认版本，不改 `PATH`，也不管理包和项目。做出的安装包只用来测试，**请不要发布**。

## 不安装，直接运行

```sh
cargo run -p python_manager -- --data examples/python_manager/sandbox
```

这样运行时，所有内容都在这个目录里。Python 来自 [python-build-standalone](https://github.com/astral-sh/python-build-standalone)，每个大约 25 MB。这样运行的管理器不能更新自己。

## 打包

```sh
cargo run -p python_manager --bin package_manager -- --version 1.0.0
```

产物在 `target/python_manager`：

| 文件 | 用途 |
|---|---|
| `python_manager_1.0.0_setup.exe`（macOS 上是 `.dmg`） | 离线包 |
| `python_manager_1.0.0_online_setup.exe`（macOS 上是 `.dmg`） | 在线包，安装时下载 |
| `server/` | 上传到服务器的清单和包。`latest.manifest` 是最新版的清单，管理器用它检查更新 |
| `secret.key` | 第一次打包时生成的密钥。真实项目要妥善保管它 |

## 更新自己

1. 打包 1.0.0 并安装。
2. 打包新版，并用 `--previous` 指出旧版：

   ```sh
   cargo run -p python_manager --bin package_manager -- --version 1.1.0 --previous 1.0.0
   ```

3. 启动本地服务器，再打开管理器，它会提示有新版：

   ```sh
   cargo run -p example_tools --bin serve -- target/python_manager/server
   ```

服务器的地址在打包时确定，用 `--url` 可以改。

## Deeplink

安装后，`rs-setup-python://version/3.14` 会打开管理器并定位到 Python 3.14。链接不会安装、升级或卸载任何东西。

## 和 uv 对比

两者安装的是同样的压缩包。在 Windows 上用 Python 3.14.10 逐个文件比较过，除了下面列出的，内容完全相同。

| | 这个示例 | [uv](https://docs.astral.sh/uv/concepts/python-versions/) |
|---|---|---|
| 目录 | 每个小版本一个，路径不变 | 每个补丁版本一个，另有指向最新补丁版本的链接 |
| 升级 | 替换整个目录，要先关掉正在用它的程序 | 保留旧的补丁版本，直到用户卸载 |
| 直接装在 Python 里的包 | 升级前列出，用户同意后删除 | 留在旧的补丁版本里 |
| `EXTERNALLY-MANAGED` | 有，并提示创建虚拟环境 | 有 |
| `BUILD` 文件 | 没有，构建日期记在 Receipt 里 | 有 |
| macOS 的 sysconfig | 只修正安装路径 | 还修正编译器等设置 |
| macOS 的 libpython | 不改 | 修正安装名 |
| `PATH` 里的命令、Windows 注册表 | 没有 | 有 |

## 代码

| 文件 | 内容 |
|---|---|
| [`src/pythons.rs`](src/pythons.rs) | 下载、解压、安装、升级和卸载 Python |
| [`src/offers.rs`](src/offers.rs) | 有哪些版本可以安装 |
| [`src/changes.rs`](src/changes.rs) | 解压后改动的内容 |
| [`src/manager.rs`](src/manager.rs) | 更新和卸载管理器自己 |
| [`src/instance.rs`](src/instance.rs) | 只开一个窗口，并把链接交给它 |
| [`src/manager_window.rs`](src/manager_window.rs) | 管理器的窗口 |
| [`src/setup_window.rs`](src/setup_window.rs) | 安装器的窗口，只使用 core |
