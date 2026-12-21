# Rutools

用 Rust（edition 2024）和 [CPUI 0.4.0](https://crates.io/crates/cpui) 编写的 Windows 原生本地启动器。

- 默认热键 `Ctrl + Shift + Space` 唤起悬浮搜索条（750×480），再按一次收起；完整工作台（900×600）含插件市场、分类、设置与关于页。
- 统一检索应用、Windows 设置页、Chromium 系书签、内置命令/插件、打开的窗口、剪贴板历史与本地文件索引；支持拼音全拼/首字母。
- 内置 89 个插件：含文本、编码、加密、格式转换、网络等离线小工具（color-converter 并入「屏幕取色与配色」的页签），另有 Hosts 切换 / 计算器 / 屏幕取色等 3 个本机增强与翻译 1 个；按 10 个分类目录组织。另有 25 个系统工具；三套主题、七档主题色、三档字号。
- 全部状态保存在 `%APPDATA%\rutools`，仅支持 Windows 10 / 11。

## 快速开始

```powershell
# 可选：将编译临时目录放进项目内
$env:TMP = "$PWD\tmp"; $env:TEMP = $env:TMP

cargo build --release
.\target\release\rutools.exe
```

- 依赖默认走 `.cargo/config.toml` 的 `rsproxy.cn` 镜像；改用官方源删掉该文件即可。
- release 使用 Windows GUI 子系统，debug 构建保留控制台用于查看 `eprintln!` 诊断。

## 插件目录

插件按分类放在 `src/plugins/<分类>/` 下，新增工具放进同名分类目录并在该分类 `mod.rs` 注册即可：

| 分类目录 | 侧栏名称 | 插件数 |
| --- | --- | --- |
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

## 搜索前缀

| 前缀 | 范围 |
| --- | --- |
| 无 | 全部来源分组检索（支持直接输入算式） |
| `>` | 内置命令与插件 |
| `@` | 打开的窗口 |
| `#` | 剪贴板历史 |
| `~` | 文件与文件夹（优先 Everything SDK，回退自建索引）；空 `~` 显示最近文件 |
| `?` | 文件内容（可选 Windows Search，默认关闭） |
| `=` | 表达式计算 |

文件模式：`Tab` / `Shift+Tab` 轮转文件类型（全部/文档/图片/视频/音频/压缩包/代码/文件夹），`→` 打开动作面板，`Ctrl+Shift+Y` 预览文本或图片，`Shift+↑/↓` 或 Shift 点击多选，`Ctrl+C` 复制所选文件，拖拽结果可拖到其他窗口。也可以直接搜「本地搜索」或 `find` 进入；搜索范围、排除规则、AppData 与隐藏项在 设置 → 工具与存储 → 文件索引 中配置；内容搜索开关在 设置 → 隐私与权限。

搜索语法（文件模式）：`*.pdf`、`size:>10M`、`modified:today`、`in:下载`；`Search Files` 或“文件大视图”提供宽列表 + 详情面板。

## 检查与自检

CI（[`.github/workflows/ci.yml`](.github/workflows/ci.yml)）已将格式、lint、单测与 release 构建设为硬门禁：

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
$env:RUTOOLS_SKIP_CLIPBOARD_TEST = "1"; cargo test --all-targets
cargo build --release --locked
```

- 测试分层：保持纯桌面二进制应用（不拆 `lib.rs` / 不启用 doctest）；单元测试内联在 `src/**/*.rs` 的 `#[cfg(test)] mod tests`，仓库守卫与黑盒 CLI 集成测试独立放在 `tests/`。
- 自检参数：`--dump`（输出索引规模与查询耗时）、`--scan`（等待全盘索引完成后写 `%TEMP%\rutools-scan.txt`）。
- 环境变量：`RUTOOLS_SKIP_CLIPBOARD_TEST=1`、`RUTOOLS_NO_REBUILD=1`、`RUTOOLS_HOSTS_PATH`、`RUTOOLS_HOSTS_DIR`。

## 许可

基于 [Apache License 2.0](LICENSE) 发布，Copyright 2026 lm93129。


