# aui 的 macOS 实测小程序

先回答三个问题：V1（弹窗画面）、V2（27.3 授权）、V3（后台写入）。用完即弃，不是 `aui` 的一部分。

> **还没有在 Mac 上编译或运行过。** 哪些检查过、哪些没有，见文末。

## 它会做什么、不做什么

- 只操作自己开的测试窗口。唯一的例外是 `app` 命令：只动你点名的那一个控件，动之前先说清楚并等你输入 `y`。
- 不改系统设置，权限都由你手动开关。
- 不保存任何截图。结果里没有用户名、文件路径、其他应用的名字或内容；会有你点名的那个应用的 Bundle ID。
- 所有输出都在 `~/aui-probe-results`，删掉这个文件夹就干净了。

用 Rust 写，因为 `aui` 的驱动也会用 Rust 和同一套系统接口绑定（`objc2`），测出来的就是驱动会遇到的。SwiftUI 测试窗口只能用 Swift。

## 1. 准备

需要 macOS 27.3、Xcode 命令行工具（`xcode-select --install`）、Rust 1.82 以上。Electron 测试窗口另需 Node 22.12 以上。

```sh
cd aui/probes/macos
./build.sh --electron
./build/aui-probe check
```

没有 Node 就去掉 `--electron`，Electron 会自动跳过。`check` 只看不弹窗；此时各项授权应当都是 `false`。

## 2. 按顺序测

除了标 👀 的，其余都可以放着不管，但运行时别碰键盘鼠标。

**① 什么都没授权时**

```sh
./build/aui-probe v2 --grant none
```

大多数项失败才对，这是对照组。

**② 只授权一个应用，每次询问** 👀

打开“系统设置 → 隐私与安全性”（系统是中文时，下面两项的叫法可能略有不同）：

1. **System & App Protection Override**：点 `+`，选 `build/AuiProbe.app`，再选 **Choose Apps**，只加 `build/AuiFixtureAppKit.app`，旁边选 **Ask First**。
2. **Screen & System Audio Recording**：点 `+`，加 `build/AuiProbe.app`。

用 `open build` 可以在访达里看到它们。

```sh
./build/aui-probe v2 --grant ask
```

弹出询问就点允许。请记下弹了几次、写的什么。

**③ 只授权一个应用，始终允许**

把 **Ask First** 改成 **At Any Time**：

```sh
./build/aui-probe v2 --grant always
./build/aui-probe v2 --grant always --locked --only appkit
```

第二条 👀：提示后锁屏（Ctrl+Cmd+Q），等 40 秒再解锁。

**④ 更新版本后授权还在不在**

```sh
./build.sh --bump
./build/aui-probe v2 --grant always --note after-update
```

没有固定签名，所以很可能失效，失效也是结论。有 Developer ID 的话，从第 1 步起就用 `AUI_SIGN_ID="Developer ID Application: …" ./build.sh`，结果更接近正式的 `aui.app`。失效了就把 ② 里的两项删掉重加。

**⑤ 完整授权，再测弹窗和写入**

把 AuiProbe 改成 **Override System Protections**（要输密码，警告会写得很重；第 4 节会撤销）：

```sh
./build/aui-probe v2 --grant full
./build/aui-probe v1 --other-space
./build/aui-probe v3
```

第二条 👀：中途会请你切到另一个桌面空间，听到提示音再切回来。

不想给完整授权，就在 ③ 的状态下把 `AuiFixtureSwiftUI.app` 和 `fixtures/electron/node_modules/electron/dist/Electron.app` 也加进 **Choose Apps**，跳过第一条，其余照跑。

**⑥ 你自己的应用** 👀

先在它里面打开一份不要紧的测试文档，并给 AuiProbe 加上对它的授权（⑤ 已含）：

```sh
osascript -e 'id of app "应用名"'
./build/aui-probe inspect --bundle <上面输出的 ID>
./build/aui-probe app --bundle <ID> --label "控件名" --value "验收测试"
./build/aui-probe app --bundle <ID> --label "按钮名" --press
```

`inspect` 列出的内容只显示在屏幕上，不保存。每次操作前会写明要填什么或点什么，等你输入 `y`；做完问你两个是非题。它不会自动恢复原内容。

**可选**

- **Electron 要不要单独授权辅助进程：** 在 ③ 里把上面那个 `Electron.app` 也加进 Choose Apps，运行 `./build/aui-probe v2 --grant always --only electron`。
- **从 SSH 启动：** 如果这台 Mac 本来就开着远程登录，从另一台机器登录后运行 `./build/aui-probe v2 --grant always --only appkit --no-events`。
- **命令行程序和 `.app` 的差别：** 任意一条 `v2` 命令后加 `--via cli`。这时要授权的是终端本身，不放心就跳过。

## 3. 发回来的东西

一个文件：`~/aui-probe-results/results.jsonl`。再加一句 ② 里弹了几次询问、写的什么。

## 4. 收尾

1. 在“系统设置 → 隐私与安全性”的上述两处，把 AuiProbe（以及终端，如果加过）选中，点 `−` 删掉。
2. 退出还开着的测试窗口，然后：

```sh
rm -r ~/aui-probe-results
```

## 看到这些时

| 情况 | 意思 |
| :--- | :--- |
| 系统说 AuiProbe 要控制其他应用，或无法保护你的数据 | 正是在测的授权；只在 ②③⑤ 对应的步骤里允许 |
| 要求录制屏幕 | 只用来拍测试窗口，画面不保存 |
| 加完应用，列表仍显示 “No Apps” | 27.3 的已知显示问题，关掉设置再打开看 |
| “测试窗口没有编译或安装，跳过它” | 那一种没编译成功，其余照常 |
| “测量程序中途退出了” | 已显示的结果都保存了，把最后几行一起发回来 |

## 结果怎么读

每行一个用例：`case` 是编号，`verdict` 是 `ok`、`partial`、`fail`、`skip` 或 `info`，细节在 `data`。

| 问题 | 看哪里 |
| :--- | :--- |
| V1 选哪个画面方案 | `v1.*` 的 `plan1_single_stream`（单流含子窗口且主画面尺寸不变）与 `plan2_composite`（单独拍得到子窗口）；都是 `false` 就用方案 3 |
| 编号框对不对得准 | `overlay_error_pt`，单位 pt，要求不超过 2 |
| 最小化、遮挡、其他桌面时有没有画面 | `v1.*.state.*`；`age_ticks` 是画面新旧，单位 0.1 秒 |
| 两级授权是否成立 | 对比 `v2.always.app.appkit.*`（已授权）、`v2.always.app.swiftui.*`（未授权）和 `v2.full.*` |
| `ax` 档能不能用 | `v3.*` 为 `ok`；`partial` 表示界面变了而应用数据没更新，或反过来，这类控件要标为需 `--headed` |

## 检查过什么

在 Linux 上做的：

- 全部 Rust 代码针对 `aarch64-apple-darwin` 通过了类型检查并生成了目标代码（到链接为止），用的是 `objc2` 从苹果 SDK 生成的接口绑定。
- 画面分析与参数解析有单元测试（`cargo test`），画面分析另用 Electron 测试窗口的真实截图核对过。
- Electron 测试窗口实际运行过：点击、中文输入、富文本、滚动、清空，以及“界面变了但数据没更新”都能如实报告。
- SwiftUI 测试窗口只过了语法解析，没有编译。

没有检查的：在 Mac 上链接、签名和运行；一切与授权弹窗、无障碍、画面捕获、键鼠事件有关的实际行为。
