# payload-dumper-rs

Android OTA payload dumper written in Rust - A high-performance, memory-efficient implementation for extracting partitions from Android OTA payload files.

[中文](README.zh-CN.md) | [English](README.md)

## Features

- **Multi-format support**: Local files and HTTP URLs
- **Multiple compression formats**: XZ, Brotli, ZSTD
- **Parallel processing**: Adaptive multi-threading for optimal performance
- **Interactive mode**: Select partitions with a user-friendly interface
- **Progress tracking**: Real-time progress bars with speed indicators
- **Verification**: SHA-256 hash verification of extracted partitions
- **Cross-platform**: Works on Linux, macOS, and Windows

## Installation

### From source

```bash
git clone https://github.com/xishang0128/payload-dumper-rs.git
cd payload-dumper-rs
cargo build --release
```

The binary will be available at `target/release/payload-dumper`.

## Usage

### Extract all partitions

```bash
payload-dumper extract payload.bin --all
```

### Extract specific partitions

```bash
payload-dumper extract payload.bin --partitions system,boot,vendor
```

### Interactive partition selection

```bash
payload-dumper extract payload.bin
```

### Extract from HTTP URL

```bash
payload-dumper extract https://example.com/payload.bin --all
```

### List partitions

```bash
payload-dumper list payload.bin
```

### List partitions as JSON

```bash
payload-dumper list payload.bin --json
```

### Extract metadata

```bash
payload-dumper metadata payload.bin
```

## Command Line Options

### Extract Command

- `-o, --out <DIR>`: Output directory (default: "output")
- `-p, --partitions <NAMES>`: Comma-separated list of partitions to extract
- `-a, --all`: Extract all partitions
- `-c, --cpu-count <NUM>`: Number of CPU cores to use (0 = auto-detect)
- `-v, --verify`: Verify extracted partitions using SHA-256

### List Command

- `-o, --out <DIR>`: Output directory for saved partition info
- `-p, --partitions <NAMES>`: Filter specific partitions
- `-j, --json`: Output as JSON
- `-s, --save`: Save partition info to file

### Metadata Command

- `-o, --out <DIR>`: Output directory for metadata (default: "output")
- `-j, --json`: Output metadata as JSON

## Performance Tuning

### CPU Core Usage

Control CPU utilization:

```bash
# Use all available cores
payload-dumper extract payload.bin

# Limit to 4 cores
payload-dumper extract payload.bin --cpu-count 4
```

## Supported Operation Types

- `REPLACE`: Direct data replacement
- `REPLACE_XZ`: XZ compressed data
- `REPLACE_BZ`: Bzip2 compressed data (legacy)
- `ZERO`: Write zeros to blocks
- `SOURCE_COPY`: Copy from source partition (differential updates)
- `SOURCE_BSDIFF`: Binary diff with source
- `BROTLI_BSDIFF`: Brotli compressed binary diff
- `ZSTD`: ZSTD compressed data
- And more...
