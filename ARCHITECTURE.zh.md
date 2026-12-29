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
- **detect** 判断未安装、旧版、同版或新版。Receipt 还在但安装目录已经没了，算作未安装，例如用户把 `.app` 拖进了废纸篓。
- **plan** 不改动系统，UI 可以先展示再让用户确认。
- **execute** 按下面的顺序执行。
- **Journal** 在每次改动之前落盘。启动时发现残留的 Journal，说明上次崩溃了，要先恢复再做别的事。
- **Receipt** 记录版本、安装目录和各个 `Action` 的返回值。

### 整体替换

**安装目录整个归安装器所有。** 升级和修复会把它整个换成新版，卸载会把它整个删除。应用或用户放在里面的任何东西都会丢失，所以应用必须把数据写在别处。

所有平台都是这个规则。macOS 上的安装目录就是 `.app` 本身，多出一个文件就可能让签名失效，所以本来就只能这样做。

执行顺序：

1. 把新版解压到安装目录旁边的暂存目录，校验哈希。
2. 等到没有程序从安装目录运行。等不到就询问 `Observer`。
3. 用新目录换掉旧目录。
4. 写入快捷方式和注册表，记下原来的值。
5. 依次执行各个 `Action`。
6. 写入 Receipt。到这里安装就算成功，之后不再回滚。
7. 撤销新版不再使用的 `Action`，删除旧目录。删不掉就留到下次清理。

前六步中任何一步失败，都会恢复到执行前的状态。升级期间磁盘上同时有新旧两份。

### 安装目录

- 默认是 `%LOCALAPPDATA%\<发布者>\<名称>`，macOS 上是 `/Applications/<名称>.app`，没有写权限时用 `~/Applications`。应用可以在 `Definition` 里改掉默认位置。
- Windows 的默认位置和一些库存放应用数据的位置相同，例如 Rust 的 `directories`。应用要么把数据写到别处，要么改掉默认位置。引擎不检查这一点。
- 目录不存在、为空，或 Receipt 证明是我们装的，才会直接替换。否则 plan 会报告冲突，只有调用方明确同意才继续。
- 让用户选择位置时，选的是上级目录，应用目录建在它里面。

### 安装器自己的文件

Receipt、Journal 和卸载程序不在安装目录里，而在 `Locations::state` 下以应用 id 命名的目录中。Windows 上默认是 `%LOCALAPPDATA%\rs_setup\<应用 id>`，macOS 上是 `~/Library/Application Support/rs_setup/<应用 id>`。

- 只有开发者能修改 `state`，用户不能，因为安装器要先在这里找到 Receipt，才知道应用装在哪里。
- **应用发布后不要再改 `state`。** 新版安装器只在新位置找 Receipt，找不到就当作没装过，旧的卸载程序也会留在原处。引擎发现不了这种情况。
- `state` 不能放在安装目录里，否则引擎会报错。

### 自定义 Action

`Action` 用来做复制文件以外的事，例如注册驱动。

- `apply` 的返回值写进 Receipt。升级时，它能拿到上一版的返回值。
- `revert` 恢复到上一版的状态。没有上一版时，就恢复到从未执行过的状态。重复执行必须安全。
- 新版不再使用的 `Action` 要在 `Definition` 里声明为已退役，否则没有代码能撤销它，plan 会报错。
- 会被其他程序长期占用的文件，例如被资源管理器加载的 shell 扩展 DLL，应由 `Action` 装到安装目录以外，并按哈希区分版本。Windows 上只要有一个文件被占用，整个目录就无法替换。

### 其他规则

- URL scheme 如果后来被别的程序接管，卸载时不会动它。
- 引擎不弹窗、不提问。目录被占用时询问 `Observer`，由它决定重试或中止。
- 引擎是阻塞的，线程由调用方决定。
- 同一个应用同时只能有一个安装器在运行。
- 降级默认拒绝，只有调用方明确同意才继续。
- 恢复只保证进程被杀的情况。突然断电会尽力处理，但不作保证。
- payload 内的路径用 `RelPath` 表示，不可能指向安装目录之外。
- 公共 API 只放各平台语义一致的东西，其余放在 `os::windows` 和 `os::macos`。

## 打包

| | Windows | macOS |
|---|---|---|
| 产物 | 单个 `setup.exe` | `.dmg`，内含安装器 `.app` |
| payload | 附在 exe 末尾 | `Contents/Resources` |
| 签名顺序 | 先签卸载程序并放进 payload，附加 payload 后再签整体 | 先签名并公证内层 app，再打包、签名并公证外层 |

- Windows 的卸载程序放在安装目录之外，和 Receipt 在一起。它就是同一个安装器，只是 payload 里没有文件。正在运行的程序删不掉自己，但可以移动自己，所以卸载时它把自己移到临时目录，那一份会留下。
- Windows 的安装器应该嵌入 manifest，声明 `asInvoker` 和 Common-Controls 6，写法见 [demo 的 build.rs](examples/demo/build.rs)。文件名含 `setup` 的程序没有它可能会要求提权。
- macOS 没有卸载入口。用户把 `.app` 拖进废纸篓，或者用 `--uninstall` 运行安装器。
- macOS 可能会询问用户是否允许安装器修改其他应用（App Management）。
- 签名由项目自己的函数完成，bundle 只负责在正确的时机调用它。
- payload 流式读取，不用 `include_bytes!`。
- 必须保留符号链接和可执行位，否则 macOS 的 framework 会损坏。
- 压缩先用 zstd，格式里保留 codec 标识，之后与 LZMA2 比较体积。

## 第一版边界

**做：** 当前用户的安装、升级、修复和卸载；失败回滚；Windows 快捷方式、“已安装的应用”条目、URL scheme 和占用检测；单次提权执行命令；中英日三语；日志；无人值守命令行。

**不做：** 全机安装、移动已有安装、在线组件下载、增量更新、多卷包、独立 CLI、Linux。

检查和下载更新由应用负责。应用下载新安装器后运行：

```text
setup.exe --silent --wait-pid <pid> --relaunch
```

命令行用 clap 解析，`--help` 会列出全部参数。应用可以把 `cli::Args` 用 `#[command(flatten)]` 合并进自己的类型，加上自己的参数。Windows 上的安装器通常没有终端，所以外壳的 `parse_args` 用原生对话框显示错误和帮助。

Linux 以后由 `rs_setup_bundle` 生成 `.deb`，文件交给 dpkg 管理。

## 测试

| 在哪里 | 什么时候 | 测什么 |
|---|---|---|
| 本地 macOS | push 之前 | 全部测试、打包好的 demo 的完整流程，以及外壳的界面 |
| GitHub Actions Windows | PR 和 `main` 的 push | 全部测试。另外用打包好的 demo 在真实的注册表和目录上走完安装、升级和卸载 |
| x64 Windows 真机 | 发版前，手动 | 见下面的清单 |

不使用 Wine 和 Windows 虚拟机。CI 不跑 macOS，所以 push 前必须在本地跑测试。

在 macOS 上可以先检查 Windows 代码能否编译：

```sh
CC_x86_64_pc_windows_gnu=true AR_x86_64_pc_windows_gnu=true \
  cargo clippy --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
```

两个变量用来跳过 zstd 的 C 代码，检查 Rust 代码不需要它。

打包好的 demo 的完整流程默认不运行，要单独启动。它在 macOS 上只写临时目录，在 Windows 上会用到真实的注册表和目录：

```sh
cargo test -p demo --test packaged -- --ignored
```

文件系统不做 mock，测试用临时目录，通过 `Locations` 指定。测试会在每一步让引擎失败，也会在每一步强杀它，以验证回滚和恢复。Windows 上的测试把注册表项写在一个临时的键下面，用完就删。

### 发版前的 Windows 清单

- [x] 干净系统上安装，SmartScreen 和签名显示正常
- [x] 界面在 100% 和 150% 缩放下正常，中日文没有缺字
- [x] 应用运行时升级，占用提示正确
- [x] UAC 弹窗点“否”时，能恢复原状
- [x] 从“已安装的应用”卸载，没有残留
- [x] 从同一应用的 Inno Setup 版本迁移
- [x] 用一个体积大、带自定义 `Action` 的应用走一遍

## 待验证

- 虚拟机、远程桌面和旧显卡上能否打开窗口。打不开时要退到原生对话框。
- macOS 上原生对话框的内容和外观。
- macOS 上用正式证书签名并公证。目前只测过 ad-hoc 签名。
