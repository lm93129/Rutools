# 本地补丁说明

本目录是 `rarchive 0.1.2` 的 vendored 副本（MIT，见 `LICENSE`），仅用于 rutools 的 `.rar` 目录树预览。

相对上游的改动：

- `Cargo.toml`：移除 `zstd` 依赖（RAR 读取不需要它；主项目 ZIP/7z 使用自己的 `zip` / `sevenz-rust2`），移除 CLI 二进制声明，`lzma-rust2` 升到 `0.27` 与主项目统一。
- `src/zip.rs`：zstd 压缩方法的 ZIP 条目改为返回 `Unsupported("zstd")`。
- `src/sevenz.rs`：ZSTD coder 改为返回 `Unsupported("zstd")`。
- `src/lib.rs`：放行上游代码触发的若干 Clippy lint，保持主项目 `-D warnings` 基线通过。

其余 RAR 1.5–5 / ZIP / 7z 读取代码保持上游 0.1.2 原样。
