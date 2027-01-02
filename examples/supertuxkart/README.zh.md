# SuperTuxKart 示例

[English](README.md) | [中文](README.zh.md)

给一个现成的游戏 [SuperTuxKart](https://supertuxkart.net) 做安装器，游戏本身不知道它。这个示例用来测试大文件：离线包、在线包、增量升级和组件。

游戏文件不在仓库里，做出的安装包只用来测试，**请不要发布**。

## 打包

1. 从[游戏的发布页](https://github.com/supertuxkart/stk-code/releases)下载并解压，Windows 用 `-win.zip`，macOS 用 `-mac-signed.zip`，每个大约 750 MB。
2. 运行打包程序：

   ```sh
   cargo run -p supertuxkart --bin package_game -- --version 1.5.0 --game <路径>
   ```

   `<路径>` 在 Windows 上是含有 `stk-code` 的目录，在 macOS 上是 `SuperTuxKart.app`。

产物在 `target/supertuxkart`：

| 文件 | 用途 |
|---|---|
| `supertuxkart_1.5.0_setup.exe`（macOS 上是 `.dmg`） | 离线包，包含整个游戏 |
| `supertuxkart_1.5.0_online_setup.exe`（macOS 上是 `.dmg`） | 在线包，安装时下载 |
| `server/` | 上传到服务器的清单和包 |
| `secret.key` | 第一次打包时生成的密钥。真实项目要妥善保管它 |

## 在线安装

在线包从 `http://127.0.0.1:8000` 下载。用 `package_game` 的 `--url` 可以改成别的地址。先启动本地服务器，再运行在线包：

```sh
cargo run -p example_tools --bin serve -- target/supertuxkart/server
```

## 升级

先打包旧版，再打包新版，并用 `--previous` 指出旧版：

```sh
cargo run -p supertuxkart --bin package_game -- --version 1.5.0-beta1 --game <旧版>
cargo run -p supertuxkart --bin package_game -- --version 1.5.0 --previous 1.5.0-beta1 --game <新版>
```

装好旧版后运行新版的在线包，它只下载变化的部分。

## 组件

Windows 上，音乐和一部分竞技场可以不装，以后再运行安装包就能增减。没有音乐文件时，`music` 目录也必须在，否则游戏不启动，所以这个目录总是安装。大奖赛和挑战用到的赛道也总是安装。

macOS 上没有组件，因为 `.app` 的签名覆盖每个文件。
