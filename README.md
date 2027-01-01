<div align="center">

<img src="assets/icon-256.png" alt="Rutools 图标" width="128" height="128">

# Rutools

**用 Rust（edition 2024）和 [CPUI 0.4.0](https://crates.io/crates/cpui) 编写的 Windows 原生本地启动器。快速，低内存。**

[![CI](https://github.com/lm93129/Rutools/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/lm93129/Rutools/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/lm93129/Rutools?style=flat-square)](https://github.com/lm93129/Rutools/releases/latest)
[![License](https://img.shields.io/github/license/lm93129/Rutools?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows&logoColor=white)](https://github.com/lm93129/Rutools/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-edition%202024-orange?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)

[特性](#特性) · [快速开始](#快速开始) · [使用](#使用) · [插件](#插件) · [开发](#开发) · [贡献](#贡献) · [许可](#许可)

</div>

---

Rutools 是常驻系统托盘的 Windows 本地启动器。默认按 `Alt + Space` 唤起悬浮搜索条，统一检索应用、Windows 设置页、Chromium 系书签、内置命令与插件、打开的窗口、剪贴板历史与本地文件索引，也能直接输入算式求值。

![Rutools 主界面](assets/screenshot.png)

## 特性

- **一键唤醒**：默认 `Alt + Space` 呼出悬浮搜索条，再按一次收起；可在 设置 → 快捷键 中改键，或切换为直接呼出 900×600 的工作台。
- **统一搜索**：应用、Windows 设置页、Chromium 系书签、内置命令与插件、打开的窗口、剪贴板历史与本地文件索引；支持拼音全拼 / 首字母。
- **文件搜索**：多卷 USN 增量索引，Everything SDK 优先、自建索引兜底；支持 `*.pdf`、`size:>10M`、`modified:today`、`in:下载` 等筛选语法，7 类文件类型筛选与 4 种排序、多选、文本 / 图片 / Markdown / PDF / 音视频 / 字体 / 邮件 / 表格 / 文档 / 压缩包 / 十六进制 / 信息卡预览。
- **89 个内置插件 · 10 个分类**：文本、编码、加密、格式转换、网络、开发、图像媒体等离线小工具；另有 25 个系统工具。
- **可调外观**：2 套主题（冷雾陶瓷 / 棱镜深空）与 3 档界面字号。
- **本机集成**：托盘图标、开机自启、单实例、全屏免打扰、快捷启动页、剪贴板历史。
- 全部状态保存在 `%APPDATA%\rutools`，仅支持 Windows 10 / 11。

## 快速开始

### 下载

从 [GitHub Releases](https://github.com/lm93129/Rutools/releases/latest) 下载最新的 `rutools.exe`（Windows 10 / 11 x64），双击即可运行。同一 Release 还提供 `rutools.exe.sha256` 校验和。

### 从源码构建

需要 Rust 工具链（edition 2024）。

```powershell
# 可选：将编译临时目录放进项目内
$env:TMP = "$PWD\tmp"; $env:TEMP = $env:TMP

cargo build --release
.\target\release\rutools.exe
```

- 依赖默认走 `.cargo/config.toml` 的 `rsproxy.cn` 镜像；改用官方源删掉该文件即可。
- release 使用 Windows GUI 子系统，debug 构建保留控制台用于查看 `eprintln!` 诊断。

## 使用

### 搜索前缀

| 前缀 | 搜索范围 |
| :---: | --- |
| 无 | 全部来源分组检索（支持直接输入算式） |
| `>` | 内置命令与插件 |
| `@` | 打开的窗口 |
| `#` | 剪贴板历史 |
| `~` | 文件与文件夹（优先 Everything SDK，回退自建索引）；空 `~` 显示最近文件 |
| `?` | 文件内容（可选 Windows Search，默认关闭） |
| `=` | 表达式计算 |

### 搜索结果操作

- `↑` / `↓` 或点击结果进入结果态后，`Space` 打开 / 关闭同窗口预览弹窗（文本、图片、Markdown、PDF、音视频、字体、邮件、表格、文档、压缩包、十六进制或信息卡）：Markdown 按标题、列表、代码块与表格排版，PDF 用 Windows 自带的 PDF 引擎按真实页面比例占位，滚动到可见页才按需渲染（位图缓存有上限，可连续浏览全部页面）；音视频优先用纯 Rust 的 FilmCraft 解码并配 WASAPI 输出（播放 / 暂停、进度条与时间显示，支持 H.264 / HEVC / VP9 / AV1 / ProRes 与 MP3 / AAC / FLAC / Opus 等常见编码），视频规格高于 1080p、高帧率或 AV1 时先尝试 Windows Media Foundation（MFPlay），软件解码失败也会自动兜底到 MFPlay；两者都无法播放时保留封面、时长、分辨率、编码与容器信息卡，并显示「该编码暂不支持内置播放，点击用默认应用打开」，可直接点按钮用默认应用打开；`.ttf` / `.otf` / `.ttc` / `.otc` 显示字体族、样式、字重、字形数与多字号示例；`.eml` 显示邮件头、正文与附件清单；`.csv` / `.tsv` / `.tab` / `.psv` 以可双轴滚动的表格显示（前 2000 行、前 64 列）；`.html` / `.htm` / `.xhtml` 清除脚本与样式后显示文本、链接、列表与表格，`.rtf` 提取段落与粗体 / 斜体 / 删除线，`.odt` / `.ods` / `.odp` 等 OpenDocument 提取文字与表格（不含图片与版式，不包含 docx / xlsx / pptx 等 Office 套件）；`.zip` / `.rar` / `.7z` / `.tar` 及 `tar.gz` / `tar.xz` / `tar.bz2` 等显示压缩包目录树、解压 / 压缩体积（单文件 `.gz` / `.xz` / `.bz2` 显示概要；不支持 `.zst` / `.tar.zst`）；未知二进制读取前 8 KiB 显示十六进制与 ASCII 转储；`.exe` / `.dll` 等信息卡显示 PE 架构与版本资源，`.cer` / `.crt` / `.der` / `.pem` 证书显示主题、颁发者与有效期，文件夹显示修改时间、直接子项与（有统计上限的）总大小；`Enter` / 双击打开，`Esc` 或点击弹窗外可关闭。
- 文件模式另支持：`Tab` / `Shift+Tab` 轮转文件类型（全部 / 文档 / 图片 / 视频 / 音频 / 压缩包 / 代码 / 文件夹）、`→` 打开动作面板、`Ctrl+Shift+Y` 预览、`Shift+↑/↓` 或 Shift 点击多选、`Ctrl+C` 复制所选文件，拖拽结果可拖到其他窗口。
- 也可以直接搜「本地搜索」或 `find` 进入文件模式。
- 搜索范围、排除规则、AppData 与隐藏项在 设置 → 工具与存储 → 文件索引 中配置；内容搜索开关在 设置 → 隐私与权限。

### 文件搜索语法

文件模式支持 `*.pdf`、`size:>10M`、`modified:today`、`in:下载`；`Search Files` 或“文件大视图”提供宽列表 + 详情面板。

## 插件

插件按分类放在 `src/plugins/<分类>/` 下，新增工具放进同名分类目录并在该分类 `mod.rs` 注册即可。

| 分类目录 | 侧栏名称 | 插件数 |
| --- | --- | ---: |
| `crypto` | 加密安全 | 11 |
| `converter` | 格式转换 | 19 |
| `web` | Web 开发 | 16 |
| `media` | 图像媒体 | 5 |
| `dev` | 开发工具 | 14 |
| `network` | 网络工具 | 7 |
| `math` | 数学计算 | 4 |
| `measurement` | 测量计时 | 3 |
| `text` | 文本处理 | 8 |
| `data` | 数据校验 | 2 |

<details>
<summary>查看全部 89 个内置插件</summary>

- **加密安全（11）**：令牌生成器、文本哈希、bcrypt 密码哈希、UUID 生成器、ULID 生成器、文本加密/解密、BIP39 助记词、密码强度分析、RSA 密钥对、PDF 签名检查、HMAC 生成器
- **格式转换（19）**：Base64 编解码、大小写转换、日期时间转换、进制转换、罗马数字转换、Base64 文件转换、文本转北约字母表、文本↔二进制、文本↔Unicode、列表转换、YAML 转 JSON、JSON 转 YAML、YAML 转 TOML、TOML 转 YAML、JSON 转 TOML、TOML 转 JSON、XML 转 JSON、JSON 转 XML、Markdown 转 HTML
- **Web 开发（16）**：URL 编码/解码、HTML 实体转义、URL 解析器、设备信息、Basic Auth 生成器、Meta 标签生成器、OTP 生成与校验、MIME 类型、JWT 解析器、按键信息、Slugify、HTML 编辑器、User-Agent 解析、HTTP 状态码、JSON 差异、安全链接解码
- **图像媒体（5）**：二维码生成、屏幕取色与配色、WiFi 二维码、摄像头拍照与录制、SVG 占位图
- **开发工具（14）**：Git 备忘录、随机端口、Crontab 生成器、JSON 查看器、JSON 压缩、JSON 转 CSV、SQL 美化、Chmod 计算器、docker run → compose、XML 格式化、YAML 查看器、邮箱规范化、正则测试、正则备忘录
- **网络工具（7）**：Hosts 切换、IPv4 子网计算器、IPv4 地址转换、IPv4 范围展开、MAC 地址查厂商、MAC 地址生成、IPv6 ULA 生成
- **数学计算（4）**：计算器、计算稿纸、ETA 计算器、百分比计算器
- **测量计时（3）**：计时器、温度转换、基准测试
- **文本处理（8）**：Lorem ipsum 生成器、文本统计、Emoji 选择器、字符串混淆、文本差异、Numeronym 生成器、ASCII 大字、翻译
- **数据校验（2）**：电话号码解析、IBAN 校验与解析

</details>

<details>
<summary>25 个系统工具</summary>

控制面板、Windows 设置、此电脑、文件资源管理器、任务管理器、设备管理器、磁盘管理、服务、系统信息、任务计划程序、事件查看器、系统配置、资源监视器、远程桌面连接、环境变量、卸载程序、电源选项、鼠标设置、Windows PowerShell、命令提示符、Windows 终端、注册表编辑器、记事本、画图、截图工具

</details>

## 开发

[CI](.github/workflows/ci.yml) 已将格式、lint、单测与 release 构建设为硬门禁：

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
$env:RUTOOLS_SKIP_CLIPBOARD_TEST = "1"; cargo test --all-targets
cargo build --release --locked
```

- 测试分层：保持纯桌面二进制应用（不拆 `lib.rs` / 不启用 doctest）；单元测试内联在 `src/**/*.rs` 的 `#[cfg(test)] mod tests`，仓库守卫与黑盒 CLI 集成测试独立放在 `tests/`。
- 自检参数：`--dump`（输出索引规模与查询耗时）、`--scan`（等待全盘索引完成后写 `%TEMP%\rutools-scan.txt`）。
- 环境变量：`RUTOOLS_SKIP_CLIPBOARD_TEST=1`、`RUTOOLS_NO_REBUILD=1`、`RUTOOLS_HOSTS_PATH`、`RUTOOLS_HOSTS_DIR`。

## 贡献

欢迎通过 [Issue](https://github.com/lm93129/Rutools/issues) 反馈问题或提交 Pull Request；提交前请先跑通[开发](#开发)一节的检查。

## 许可

基于 [Apache License 2.0](LICENSE) 发布，Copyright 2026 lm93129。

---

<p align="center">如果这个项目对你有帮助，欢迎点一个 ⭐ Star。</p>
