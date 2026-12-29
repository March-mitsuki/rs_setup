# rs_setup 架构

[English](ARCHITECTURE.md) | [中文](ARCHITECTURE.zh.md)

rs_setup 是一个事务式安装引擎，加一个可选的外壳（shell）。功能范围参考 Inno Setup，设计不参考。

## Crate

| crate | 职责 |
|---|---|
| `rs_setup` | 门面。默认只导出 core，`shell` feature 把外壳导出为 `rs_setup::shell` |
| `rs_setup_core` | 引擎、payload 格式和平台实现。不依赖 UI 和 async |
| `rs_setup_shell` | 默认外壳，使用 eframe 和 egui_component |
| `rs_setup_bundle` | 打包端：收集、压缩、组装、调用签名。只在开发机或 CI 上运行 |

外壳单独成 crate，因为 egui 经常有破坏性升级，不该连累只用 core 的用户。

## 一次安装

```text
Definition + Payload → detect → plan → execute → Receipt
                                          └ Journal（失败或崩溃后回滚）
```

- **Definition** 用 Rust 写，描述应用本身。文件清单、哈希和版本来自 payload 的 **Manifest**，不重复写。
- **detect** 判断未安装、旧版、同版或新版。
- **plan** 不改动系统，UI 可以先展示再让用户确认。
- **execute** 先把文件解压到同卷的暂存目录并校验哈希，再逐个替换。
- **Journal** 在每次改动之前落盘。启动时发现残留的 Journal，说明上次崩溃了，从后往前撤销。
- **Receipt** 记录装了什么。升级和卸载只删除其中列出的路径。

### 规则

- 引擎不弹窗、不提问。文件被占用时询问 `Observer`，由它决定重试、推迟或中止。
- 引擎是阻塞的，线程由调用方决定。
- 内容相同的文件不重写，即使它正被占用。
- 不删除 Receipt 之外的任何文件，所以应用写在安装目录里的数据不会丢。
- payload 内的路径用 `RelPath` 表示，不可能指向安装目录之外。
- 自定义 `Action` 的返回值写进 Receipt，供以后的版本撤销。`revert` 必须允许重复执行。
- 公共 API 只放各平台语义一致的东西，其余放在 `os::windows` 和 `os::macos`。

## 打包

| | Windows | macOS |
|---|---|---|
| 产物 | 单个 `setup.exe` | `.dmg`，内含安装器 `.app` |
| payload | 附在 exe 末尾 | `Contents/Resources` |
| 默认位置 | `%LOCALAPPDATA%\<发布者>\<名称>` | `/Applications`，无权限时用 `~/Applications` |
| 签名顺序 | 先签卸载程序并放进 payload，附加后再签整体 | 先签名并公证内层 app，再打包、签名并公证外层 |

- payload 流式读取，不用 `include_bytes!`。
- 必须保留符号链接和可执行位，否则 macOS 的 framework 会损坏。
- 压缩先用 zstd，格式里保留 codec 标识，再用真实产物与 LZMA2 比较体积。

## 第一版边界

**做：** 当前用户的安装、升级、修复和卸载；失败回滚；Windows 快捷方式、“已安装的应用”条目、URL scheme 和占用检测；单次提权执行命令；中英日三语；日志；无人值守命令行。

**不做：** 全机安装、移动已有安装、在线组件下载、增量更新、多卷包、独立 CLI、Linux。

检查和下载更新由应用负责。应用下载新安装器后运行：

```text
setup.exe --silent --wait-pid <pid> --relaunch
```

Linux 以后由 `rs_setup_bundle` 生成 `.deb`，文件交给 dpkg 管理。

## 测试

| 在哪里 | 什么时候 | 测什么 |
|---|---|---|
| 本地 macOS | push 之前 | 全部测试，以及外壳的界面 |
| GitHub Actions Windows | PR 和 `main` 的 push | 全部测试。引擎完成后，再用 demo 无人值守地走完安装、升级和卸载 |
| x64 Windows 真机 | 发版前，手动 | 见下面的清单 |

不使用 Wine 和 Windows 虚拟机。CI 不跑 macOS，所以 push 前必须在本地跑测试。

在 macOS 上可以先检查 Windows 代码能否编译：

```sh
cargo check --workspace --all-features --target x86_64-pc-windows-gnu
```

文件系统不做 mock，测试用临时目录，通过 `Locations` 指定。引擎要能在每一步注入失败，以验证回滚。

### 发版前的 Windows 清单

- [ ] 干净系统上安装，SmartScreen 和签名显示正常
- [ ] 界面在 100% 和 150% 缩放下正常，中日文没有缺字
- [ ] 应用运行时升级，占用提示正确
- [ ] UAC 弹窗点“否”时，能恢复原状
- [ ] 从“已安装的应用”卸载，没有残留
- [ ] 从同一应用的 Inno Setup 版本迁移
- [ ] 用一个体积大、带自定义 `Action` 的真实应用走一遍

## 进度

已实现：清单扫描、路径校验、detect、plan、Receipt 读写、命令行解析、外壳的页面流程。

其余入口返回 `Error::NotImplemented`。接下来按这个顺序做：

1. 引擎的 execute 和 uninstall，含回滚、崩溃恢复和故障注入。
2. Windows 和 macOS 平台层，同时进行。
3. 打包端。
4. 用真实应用验证，先 Windows，后 macOS。

## 待验证

- 虚拟机、远程桌面和旧显卡上能否打开窗口。打不开时要退到原生对话框。
- Windows 可能因为文件名含 `setup` 而要求提权（错误 740），影响 `cargo test`。需要时给可执行文件嵌入 `asInvoker` manifest。
