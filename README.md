# QuickTranslate

一个常驻托盘、随叫随到的 Windows 弹窗翻译小工具（Tauri 2 + Rust + 原生 HTML/CSS/JS）。

## 功能

- **Alt + T**：翻译当前划词或剪贴板
  - 先模拟 `Ctrl+C` 读取当前选中的文字；没有选中时改用剪贴板里的文本
  - 读取后会恢复原来的剪贴板文本
  - 两者都没有时，自动退回输入框模式
- **Alt + Shift + T**：弹出翻译小组件
  - 自动预填剪贴板文本并翻译，文字处于全选状态，直接打字即可替换
  - 空剪贴板时聚焦输入框，输入后按 `Enter` 翻译（`Shift+Enter` 换行）
- 自动识别源语言，默认在中文 ↔ 英文之间自动判断方向
- 结果区支持复制、语言互换、失败重试；输入变化后自动重新翻译（600ms 防抖）
- 托盘菜单：翻译剪贴板/划词、打开翻译组件、设置、开机自启、退出；左键单击托盘图标打开组件
- 设置：修改两个全局快捷键（点击后直接按新组合键）、目标语言、开机自启
- 弹窗无边框、置顶、不占任务栏，出现在鼠标附近并自动避开屏幕边缘；失焦或按 `Esc` 隐藏
- 单实例运行；开机自启时静默启动到托盘

## 安装

运行 `dist\QuickTranslate_0.1.0_x64-setup.exe`（当前用户安装，无需管理员权限），安装到 `%LOCALAPPDATA%\QuickTranslate`，创建开始菜单快捷方式；卸载可在“设置 → 应用”里完成，或运行安装目录下的 `uninstall.exe`。

## 翻译引擎

免费、免 Key，按顺序自动回退：

1. **Google**：`clients5.google.com/translate_a/t?client=dict-chrome-ex`（自动识别语言，长文本按 1500 字分块）
2. **MyMemory**：`api.mymemory.translated.net/get`（匿名每日有额度，单次最多 500 字符，按 480 字分块）

两者都是非官方/有限额的公共接口，可能限流或失效；界面右下角会显示实际使用的引擎。输入超过 5000 字会被截断。

## 开发与构建

前置要求（Windows）：

- Rust（stable，`x86_64-pc-windows-msvc`）
- Visual Studio Build Tools 2022，勾选“使用 C++ 的桌面开发”（MSVC + Windows SDK）
- WebView2 Runtime（Windows 11 自带）
- tauri-cli 2.x（`cargo install tauri-cli --locked`，或从 GitHub Releases 下载 `cargo-tauri.exe` 放进 `~/.cargo/bin`）

```powershell
# 调试运行（debug 版保留控制台日志）
cargo run --manifest-path src-tauri/Cargo.toml

# 运行单元测试（分块、语言判断、响应解析）
cargo test --manifest-path src-tauri/Cargo.toml

# 打包 release + NSIS 安装包（在项目根目录执行）
cargo tauri build
# 产物：
#   src-tauri/target/release/quick-translate.exe
#   src-tauri/target/release/bundle/nsis/QuickTranslate_0.1.0_x64-setup.exe
```

前端是 `src/` 下的静态文件，没有 Node 依赖；修改前端后重新 `cargo build` 即可（资源在编译时嵌入）。

重新生成图标：`powershell -ExecutionPolicy Bypass -File scripts\make-icons.ps1`

调试用环境变量：`QT_FORCE_ENGINE=google` 只走 Google，`QT_FORCE_ENGINE=mymemory` 只走 MyMemory（验证备用引擎），其他非空值则模拟两个引擎都不可用（验证错误界面）。

## 配置

保存在 `%APPDATA%\com.computertools.quicktranslate\config.json`，由设置页自动维护：

```json
{
  "hotkeys": {
    "translate": { "modifiers": ["Alt"], "code": "KeyT" },
    "widget": { "modifiers": ["Alt", "Shift"], "code": "KeyT" }
  },
  "targetLang": "auto",
  "autostart": false
}
```

`modifiers` 取值：`Ctrl` / `Alt` / `Shift` / `Meta`；`code` 为键盘物理键名（如 `KeyT`、`F9`、`Space`）；`targetLang` 为 `auto` 或 `zh-CN`、`en`、`ja`、`ko`、`fr`、`de`、`es`、`ru`。

## 目录结构

```
src/                      前端弹窗（index.html / style.css / main.js）
src-tauri/
  tauri.conf.json         窗口、托盘图标、打包配置
  capabilities/           前端权限（仅 core:default）
  src/
    main.rs               入口
    lib.rs                托盘、全局热键、弹窗定位/显示、命令
    config.rs             配置读写（%APPDATA%\com.computertools.quicktranslate\config.json）
    win.rs                Win32：模拟 Ctrl+C、等待修饰键释放、圆角、焦点
    translate.rs          Google / MyMemory 引擎、分块、回退
scripts/make-icons.ps1    生成 PNG / ICO 图标
```

## 已知限制

- 前台窗口以管理员身份运行时，普通权限的本程序收不到全局热键，也无法向它模拟 `Ctrl+C`
- 少数终端、PDF 阅读器或游戏不支持模拟复制，此时会退回剪贴板/输入框
- 原剪贴板里是图片或文件时，划词复制后无法无损恢复（只恢复文本剪贴板）
- 全局快捷键会抢占其他程序里的同名组合键；若注册失败会在弹窗顶部和设置页提示
- 免费接口没有 SLA，网络不可用或接口变更时会显示错误与重试按钮
