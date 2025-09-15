# payload-dumper-rs

用 Rust 编写的 Android OTA payload 解包工具 — 一个高性能、内存高效的实现，用于从 Android OTA payload 文件中提取分区。

[中文](README.zh-CN.md) | [English](README.md)

## 特性

- **多格式支持**：本地文件与 HTTP URL
- **多种压缩格式**：XZ、Brotli、ZSTD
- **并行处理**：自适应多线程以获得最佳性能
- **交互模式**：用户友好的界面选择分区
- **进度跟踪**：带速度指示的实时进度条
- **校验**：提取分区的 SHA-256 哈希校验
- **跨平台**：适用于 Linux、macOS 和 Windows

## 安装

### 从源码构建

```bash
git clone https://github.com/xishang0128/payload-dumper-rs.git
cd payload-dumper-rs
cargo build --release
```

可执行文件将位于 `target/release/payload-dumper`。

## 使用方法

### 提取全部分区

```bash
payload-dumper extract payload.bin --all
```

### 提取指定分区

```bash
payload-dumper extract payload.bin --partitions system,boot,vendor
```

### 交互式分区选择

```bash
payload-dumper extract payload.bin
```

### 从 HTTP URL 提取

```bash
payload-dumper extract https://example.com/payload.bin --all
```

### 列出分区

```bash
payload-dumper list payload.bin
```

### 以 JSON 格式列出分区

```bash
payload-dumper list payload.bin --json
```

### 提取元数据

```bash
payload-dumper metadata payload.bin
```

## 命令行选项

### 提取命令（Extract）

- `-o, --out <DIR>`：输出目录（默认："output"）
- `-p, --partitions <NAMES>`：以逗号分隔的要提取的分区列表
- `-a, --all`：提取所有分区
- `-c, --cpu-count <NUM>`：使用的 CPU 核心数（0 = 自动检测）
- `-v, --verify`：使用 SHA-256 校验提取的分区

### 列表命令（List）

- `-o, --out <DIR>`：保存分区信息的输出目录
- `-p, --partitions <NAMES>`：筛选特定分区
- `-j, --json`：以 JSON 输出
- `-s, --save`：将分区信息保存到文件

### 元数据命令（Metadata）

- `-o, --out <DIR>`：元数据输出目录（默认："output"）
- `-j, --json`：以 JSON 输出元数据

## 性能调优

### CPU 核心使用

控制 CPU 利用率：

```bash
# 使用所有可用核心
payload-dumper extract payload.bin

# 限制为 4 个核心
payload-dumper extract payload.bin --cpu-count 4
```

## 支持的操作类型

- `REPLACE`：直接数据替换
- `REPLACE_XZ`：XZ 压缩数据
- `REPLACE_BZ`：Bzip2 压缩数据（遗留）
- `ZERO`：将区块写为零
- `SOURCE_COPY`：从源分区复制（差分更新）
- `SOURCE_BSDIFF`：与源的二进制差分
- `BROTLI_BSDIFF`：Brotli 压缩的二进制差分
- `ZSTD`：ZSTD 压缩数据
- 以及更多...
