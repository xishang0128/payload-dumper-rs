use anyhow::{Context, Result};
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;

use crate::file::Reader;
use crate::metadata::{
    install_operation::Type, ExtractedPartitionInfo, Operation, PartitionWithOps, PayloadMetadata,
};

pub type ProgressCallback = Box<dyn Fn(ProgressInfo) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct ProgressInfo {
    pub partition_name: String,
    pub total_operations: usize,
    pub completed_ops: usize,
    pub size_readable: String,
}

#[derive(Debug, Clone, Copy)]
pub enum VerificationStatus {
    Passed,
    Failed,
    Error,
    Skipped,
}

#[derive(Debug, Clone)]
pub struct VerificationResult {
    pub partition_name: String,
    pub status: VerificationStatus,
    pub expected_hash: String,
    pub actual_hash: String,
    pub message: String,
}

#[derive(Clone)]
pub struct Dumper {
    reader: Arc<Box<dyn Reader>>,
    metadata: PayloadMetadata,
    max_buffer_size: usize,
    multithread_threshold: u64,
    shared_semaphore: Arc<Semaphore>,
    decompression_semaphore: Arc<Semaphore>,
    max_concurrent_operations: usize,
    active_partitions: Arc<AtomicUsize>,
}

impl Dumper {
    pub async fn new(reader: Box<dyn Reader>) -> Result<Self> {
        let base_offset = Self::find_payload_offset(&*reader).await?;

        let metadata = PayloadMetadata::parse(&*reader, base_offset)
            .await
            .context("Failed to parse payload metadata")?;

        let cpu_count = num_cpus::get();
        let max_concurrent = (cpu_count * 4).max(16).min(64);
        let shared_semaphore = Arc::new(Semaphore::new(max_concurrent));
        let decompression_semaphore = Arc::new(Semaphore::new(cpu_count.max(8)));

        Ok(Self {
            reader: Arc::new(reader),
            metadata,
            max_buffer_size: Self::buffer_size(max_concurrent),
            multithread_threshold: 4 * 1024 * 1024,
            shared_semaphore,
            decompression_semaphore,
            max_concurrent_operations: max_concurrent,
            active_partitions: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn new_with_cpu_count(
        reader: Box<dyn Reader>,
        cpu_count: usize,
    ) -> impl std::future::Future<Output = Result<Self>> + Send {
        async move {
            let base_offset = Self::find_payload_offset(&*reader).await?;

            let metadata = PayloadMetadata::parse(&*reader, base_offset)
                .await
                .context("Failed to parse payload metadata")?;

            let max_concurrent = (cpu_count * 2).max(8).min(32);
            let shared_semaphore = Arc::new(Semaphore::new(max_concurrent));
            let decompression_semaphore = Arc::new(Semaphore::new(cpu_count.max(8)));

            Ok(Self {
                reader: Arc::new(reader),
                metadata,
                max_buffer_size: Self::buffer_size(max_concurrent),
                multithread_threshold: 4 * 1024 * 1024,
                shared_semaphore,
                decompression_semaphore,
                max_concurrent_operations: max_concurrent,
                active_partitions: Arc::new(AtomicUsize::new(0)),
            })
        }
    }

    fn buffer_size(max_concurrent: usize) -> usize {
        const TARGET_TOTAL_MB: usize = 16;
        const MIN_SIZE: usize = 16 * 1024;
        const MAX_SIZE: usize = 128 * 1024;

        let total_bytes = TARGET_TOTAL_MB * 1024 * 1024;
        let size = total_bytes / max_concurrent;
        size.clamp(MIN_SIZE, MAX_SIZE)
    }

    async fn find_payload_offset(reader: &dyn Reader) -> Result<u64> {
        let header = reader.read(0, 4).await?;
        if header.len() == 4 && &header[0..4] == b"PK\x03\x04" {
            Self::find_zip_entry_offset(reader, "payload.bin").await
        } else {
            Ok(0)
        }
    }

    async fn find_zip_entry_offset(reader: &dyn Reader, entry_name: &str) -> Result<u64> {
        let file_size = reader.size().await?;
        let mut offset = 0u64;

        while offset < file_size {
            let header = reader.read(offset, 30).await?;
            if header.len() < 30 {
                break;
            }

            if &header[0..4] != b"PK\x03\x04" {
                offset += 1;
                continue;
            }

            let filename_len = u16::from_le_bytes([header[26], header[27]]) as u64;
            let extra_field_len = u16::from_le_bytes([header[28], header[29]]) as u64;

            if filename_len > 0 {
                let filename_data = reader.read(offset + 30, filename_len as usize).await?;
                if let Ok(filename) = std::str::from_utf8(&filename_data) {
                    if filename == entry_name {
                        return Ok(offset + 30 + filename_len + extra_field_len);
                    }
                }
            }

            let compressed_size =
                u32::from_le_bytes([header[18], header[19], header[20], header[21]]) as u64;
            offset += 30 + filename_len + extra_field_len + compressed_size;
        }

        Ok(0)
    }

    pub async fn list_partitions(&self) -> Result<Vec<ExtractedPartitionInfo>> {
        Ok(self.metadata.get_partitions())
    }

    pub async fn list_partitions_as_map(&self) -> Result<HashMap<String, ExtractedPartitionInfo>> {
        Ok(self.metadata.get_partitions_map())
    }

    pub async fn extract_metadata(&self) -> Result<Bytes> {
        let metadata_offset =
            Self::find_zip_entry_offset(&**self.reader, "META-INF/com/android/metadata").await?;
        if metadata_offset > 0 {
            let data = self.reader.read(metadata_offset, 1024).await?;
            Ok(data)
        } else {
            Err(anyhow::anyhow!("Metadata not found"))
        }
    }

    pub async fn extract_partitions_with_strategy(
        &self,
        output_dir: &str,
        partition_names: &[String],
        cpu_count: usize,
        progress_callback: Option<ProgressCallback>,
    ) -> Result<()> {
        let partitions_with_ops = self.get_partitions_with_ops(partition_names).await?;

        self.extract_partitions(
            &partitions_with_ops,
            output_dir,
            cpu_count,
            progress_callback,
        )
        .await
    }

    async fn get_partitions_with_ops(
        &self,
        partition_names: &[String],
    ) -> Result<Vec<PartitionWithOps>> {
        let all_partitions = self.metadata.get_partitions_with_ops();

        if partition_names.is_empty() {
            return Ok(all_partitions);
        }

        let selected_partitions: Vec<PartitionWithOps> = all_partitions
            .into_iter()
            .filter(|p| partition_names.contains(&p.partition.partition_name))
            .collect();

        Ok(selected_partitions)
    }

    async fn extract_partitions(
        &self,
        partitions: &[PartitionWithOps],
        output_dir: &str,
        _cpu_count: usize,
        progress_callback: Option<ProgressCallback>,
    ) -> Result<()> {
        use std::sync::Arc;
        use tokio::task::JoinSet;
        let mut join_set = JoinSet::new();

        self.active_partitions
            .store(partitions.len(), Ordering::SeqCst);
        let progress_callback = Arc::new(progress_callback);

        for partition in partitions {
            let dumper = self.clone();
            let partition = partition.clone();
            let output_dir = output_dir.to_string();
            let progress_callback = Arc::clone(&progress_callback);

            join_set.spawn(async move {
                let partition_size = dumper
                    .metadata
                    .get_partition_size_in_bytes(&partition.partition);
                let operation_count = partition.operations.len();

                let progress_callback_ref = progress_callback.as_ref();
                let should_use_multithread = (partition_size > dumper.multithread_threshold
                    && operation_count > 20)
                    || (partition_size > 256 * 1024 * 1024 && operation_count > 10)
                    || (partition_size > 64 * 1024 * 1024 && operation_count > 100);

                let result = if should_use_multithread {
                    dumper
                        .extract_concurrent(&partition, &output_dir, progress_callback_ref)
                        .await
                } else {
                    dumper
                        .extract_sequential(&partition, &output_dir, progress_callback_ref)
                        .await
                };

                dumper.active_partitions.fetch_sub(1, Ordering::SeqCst);
                result
            });
        }

        while let Some(result) = join_set.join_next().await {
            result.context("Partition extraction task panicked")??;
        }

        Ok(())
    }

    async fn extract_sequential(
        &self,
        partition: &PartitionWithOps,
        output_dir: &str,
        progress_callback: &Option<ProgressCallback>,
    ) -> Result<()> {
        let output_path = format!("{}/{}.img", output_dir, partition.partition.partition_name);
        let mut output_file = File::create(&output_path)
            .await
            .context("Failed to create output file")?;

        let partition_size = self
            .metadata
            .get_partition_size_in_bytes(&partition.partition);
        output_file
            .set_len(partition_size)
            .await
            .context("Failed to set file length")?;
        let size_readable = crate::utils::format_size(partition_size);
        let total_operations = partition.operations.len();

        for (i, operation) in partition.operations.iter().enumerate() {
            Self::process_op_sync(
                &**self.reader,
                operation,
                &mut output_file,
                self.max_buffer_size,
                self.metadata.block_size,
                &self.decompression_semaphore,
            )
            .await
            .with_context(|| format!("Failed to process operation {}", i))?;

            if let Some(callback) = progress_callback {
                let progress_info = ProgressInfo {
                    partition_name: partition.partition.partition_name.clone(),
                    total_operations,
                    completed_ops: i + 1,
                    size_readable: size_readable.clone(),
                };
                callback(progress_info);
            }
        }

        output_file.flush().await?;
        Ok(())
    }

    async fn extract_concurrent(
        &self,
        partition: &PartitionWithOps,
        output_dir: &str,
        progress_callback: &Option<ProgressCallback>,
    ) -> Result<()> {
        let output_path = format!("{}/{}.img", output_dir, partition.partition.partition_name);
        let output_file = File::create(&output_path)
            .await
            .context("Failed to create output file")?;

        let partition_size = self
            .metadata
            .get_partition_size_in_bytes(&partition.partition);
        output_file
            .set_len(partition_size)
            .await
            .context("Failed to set file length")?;
        let size_readable = crate::utils::format_size(partition_size);
        let total_operations = partition.operations.len();

        use tokio::task::JoinSet;
        let mut join_set = JoinSet::new();

        drop(output_file);

        for (i, operation) in partition.operations.iter().enumerate() {
            let shared_semaphore = Arc::clone(&self.shared_semaphore);
            let decompression_semaphore = Arc::clone(&self.decompression_semaphore);
            let reader = Arc::clone(&self.reader);
            let operation = operation.clone();
            let output_path = output_path.clone();
            let max_buffer_size = if partition_size > 1024 * 1024 * 1024 {
                (self.max_buffer_size * 2).min(512 * 1024)
            } else {
                self.max_buffer_size
            };
            let block_size = self.metadata.block_size;
            let active_partitions = Arc::clone(&self.active_partitions);
            let max_concurrent_ops = self.max_concurrent_operations;
            let current_partition_size = partition_size;

            join_set.spawn(async move {
                let permit_count = Self::dynamic_permits(
                    active_partitions.load(Ordering::Acquire),
                    max_concurrent_ops,
                    current_partition_size,
                );

                let _permit = {
                    let mut permits = vec![];
                    for _ in 0..permit_count {
                        if let Ok(permit) = shared_semaphore.try_acquire() {
                            permits.push(permit);
                        } else {
                            if permits.is_empty() {
                                permits.push(shared_semaphore.acquire().await.unwrap());
                            }
                            break;
                        }
                    }
                    permits
                };

                Self::process_op_lockfree(
                    &reader,
                    &operation,
                    &output_path,
                    max_buffer_size,
                    block_size,
                    &decompression_semaphore,
                )
                .await
                .map(|_| i)
            });
        }

        let mut written_operations = 0usize;

        while let Some(result) = join_set.join_next().await {
            let _ = result.context("Task panicked")??;
            written_operations += 1;

            if let Some(callback) = progress_callback {
                if written_operations % 100 == 0 || written_operations == total_operations {
                    let progress_info = ProgressInfo {
                        partition_name: partition.partition.partition_name.clone(),
                        total_operations,
                        completed_ops: written_operations,
                        size_readable: size_readable.clone(),
                    };
                    callback(progress_info);
                }
            }
        }

        Ok(())
    }

    pub async fn verify_partitions(
        &self,
        output_dir: &str,
        partition_names: &[String],
        progress_callback: Option<ProgressCallback>,
    ) -> Result<Vec<VerificationResult>> {
        let partitions = if partition_names.is_empty() {
            self.metadata.get_partitions()
        } else {
            self.metadata
                .get_partitions()
                .into_iter()
                .filter(|p| partition_names.contains(&p.partition_name))
                .collect()
        };

        let total_partitions = partitions.len();
        use std::sync::Arc;
        use tokio::task::JoinSet;
        let mut join_set = JoinSet::new();
        let progress_callback = Arc::new(progress_callback);

        for (i, partition) in partitions.into_iter().enumerate() {
            let output_dir = output_dir.to_string();
            let progress_callback = Arc::clone(&progress_callback);
            let shared_semaphore = Arc::clone(&self.shared_semaphore);

            join_set.spawn(async move {
                let _permit = shared_semaphore.acquire().await.unwrap();

                let file_path = format!("{}/{}.img", output_dir, partition.partition_name);

                if let Some(callback) = progress_callback.as_ref() {
                    let progress_info = ProgressInfo {
                        partition_name: format!("Verifying {}", partition.partition_name),
                        total_operations: total_partitions,
                        completed_ops: i,
                        size_readable: partition.size_readable.clone(),
                    };
                    callback(progress_info);
                }

                Self::verify_single_partition_static(&file_path, &partition).await
            });
        }

        let mut results = Vec::new();
        while let Some(result) = join_set.join_next().await {
            let verification_result = result.context("Verification task panicked")??;
            results.push(verification_result);
        }

        results.sort_by(|a, b| a.partition_name.cmp(&b.partition_name));
        Ok(results)
    }

    async fn verify_single_partition_static(
        file_path: &str,
        partition: &ExtractedPartitionInfo,
    ) -> Result<VerificationResult> {
        if partition.hash.is_empty() {
            return Ok(VerificationResult {
                partition_name: partition.partition_name.clone(),
                status: VerificationStatus::Skipped,
                expected_hash: String::new(),
                actual_hash: String::new(),
                message: "No hash available in metadata".to_string(),
            });
        }

        match Self::calculate_file_hash_static(file_path).await {
            Ok(actual_hash) => {
                let status = if actual_hash.to_lowercase() == partition.hash.to_lowercase() {
                    VerificationStatus::Passed
                } else {
                    VerificationStatus::Failed
                };

                Ok(VerificationResult {
                    partition_name: partition.partition_name.clone(),
                    status,
                    expected_hash: partition.hash.clone(),
                    actual_hash,
                    message: match status {
                        VerificationStatus::Passed => "Hash verification passed".to_string(),
                        VerificationStatus::Failed => "Hash mismatch detected".to_string(),
                        _ => String::new(),
                    },
                })
            }
            Err(e) => Ok(VerificationResult {
                partition_name: partition.partition_name.clone(),
                status: VerificationStatus::Error,
                expected_hash: partition.hash.clone(),
                actual_hash: String::new(),
                message: format!("Failed to calculate hash: {}", e),
            }),
        }
    }

    async fn calculate_file_hash_static(file_path: &str) -> Result<String> {
        let mut file = File::open(file_path)
            .await
            .with_context(|| format!("Failed to open file: {}", file_path))?;

        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 32 * 1024];

        loop {
            let bytes_read = file.read(&mut buffer).await?;
            if bytes_read == 0 {
                break;
            }
            hasher.update(&buffer[..bytes_read]);
        }

        Ok(hex::encode(hasher.finalize()))
    }

    fn dynamic_permits(
        active_partitions: usize,
        max_concurrent: usize,
        partition_size: u64,
    ) -> usize {
        let is_large_partition = partition_size > 1024 * 1024 * 1024;

        let base_permits = match active_partitions {
            1 => {
                if is_large_partition {
                    4
                } else {
                    2
                }
            }
            2..=3 => {
                if is_large_partition {
                    3
                } else {
                    2
                }
            }
            4..=8 => 2,
            _ => 1,
        };

        base_permits.min(max_concurrent / 4).max(1)
    }

    async fn process_op_lockfree(
        reader: &Arc<Box<dyn Reader>>,
        operation: &Operation,
        output_path: &str,
        max_buffer_size: usize,
        block_size: u32,
        decompression_semaphore: &Arc<Semaphore>,
    ) -> Result<()> {
        use tokio::io::{AsyncSeekExt, AsyncWriteExt};

        let op_type = Type::try_from(operation.operation.r#type)
            .with_context(|| format!("Unknown operation type: {}", operation.operation.r#type))?;

        if let Some(extent) = operation.operation.dst_extents.get(0) {
            let start_block = extent.start_block.unwrap_or(0);
            let num_blocks = extent.num_blocks.unwrap_or(0);
            let file_offset = start_block * block_size as u64;

            let mut output = tokio::fs::OpenOptions::new()
                .write(true)
                .open(output_path)
                .await
                .context("Failed to open output file for writing")?;
            output.seek(tokio::io::SeekFrom::Start(file_offset)).await?;

            match op_type {
                Type::Replace => {
                    if operation.length > 0 {
                        let mut remaining = operation.length;
                        let mut current_offset = operation.offset;
                        let streaming_buffer_size = max_buffer_size;

                        while remaining > 0 {
                            let chunk_size = (remaining as usize).min(streaming_buffer_size);
                            let data = reader.read(current_offset, chunk_size).await?;
                            output.write_all(&data).await?;

                            remaining -= chunk_size as u64;
                            current_offset += chunk_size as u64;
                        }
                    }
                }
                Type::Zero => {
                    let size = num_blocks * block_size as u64;
                    let zero_chunk = vec![0u8; 128 * 1024];
                    let mut remaining = size;

                    while remaining > 0 {
                        let write_size = remaining.min(zero_chunk.len() as u64) as usize;
                        output.write_all(&zero_chunk[..write_size]).await?;
                        remaining -= write_size as u64;
                    }
                }
                Type::ReplaceXz | Type::ReplaceBz | Type::BrotliBsdiff | Type::Zstd => {
                    if operation.length > 0 {
                        let compressed_data = reader
                            .read(operation.offset, operation.length as usize)
                            .await?;
                        let _permit = decompression_semaphore.acquire().await.unwrap();
                        let decompressed = tokio::task::spawn_blocking({
                            let compressed_data = compressed_data.clone();
                            move || match op_type {
                                Type::ReplaceXz => Self::decompress_xz(&compressed_data),
                                Type::ReplaceBz => Self::decompress_bzip2(&compressed_data),
                                Type::BrotliBsdiff => Self::decompress_brotli(&compressed_data),
                                Type::Zstd => Self::decompress_zstd(&compressed_data),
                                _ => unreachable!(),
                            }
                        })
                        .await??;
                        output.write_all(&decompressed).await?;
                    }
                }
                _ => {
                    tracing::debug!("Unhandled operation type: {:?}", op_type);
                }
            }
        }

        Ok(())
    }

    async fn process_op_sync(
        reader: &dyn Reader,
        operation: &Operation,
        output_file: &mut File,
        max_buffer_size: usize,
        block_size: u32,
        decompression_semaphore: &Arc<Semaphore>,
    ) -> Result<()> {
        use tokio::io::AsyncSeekExt;

        let op_type = Type::try_from(operation.operation.r#type)
            .with_context(|| format!("Unknown operation type: {}", operation.operation.r#type))?;

        if let Some(extent) = operation.operation.dst_extents.get(0) {
            let start_block = extent.start_block.unwrap_or(0);
            let num_blocks = extent.num_blocks.unwrap_or(0);
            let file_offset = start_block * block_size as u64;

            output_file
                .seek(tokio::io::SeekFrom::Start(file_offset))
                .await?;

            match op_type {
                Type::Replace => {
                    if operation.length > 0 {
                        let read_size = operation.length;

                        let chunk_size = (read_size as usize).min(max_buffer_size);
                        if read_size as usize <= max_buffer_size {
                            let data = reader.read(operation.offset, read_size as usize).await?;
                            output_file.write_all(&data).await?;
                        } else {
                            let mut remaining = read_size;
                            let mut current_offset = operation.offset;

                            while remaining > 0 {
                                let chunk_read_size = (remaining as usize).min(chunk_size);
                                let data = reader.read(current_offset, chunk_read_size).await?;
                                output_file.write_all(&data).await?;

                                remaining -= chunk_read_size as u64;
                                current_offset += chunk_read_size as u64;
                            }
                        }
                    }
                }
                Type::ReplaceXz => {
                    if operation.length > 0 {
                        let compressed_data = reader
                            .read(operation.offset, operation.length as usize)
                            .await?;
                        let _permit = decompression_semaphore.acquire().await.unwrap();
                        let decompressed = tokio::task::spawn_blocking({
                            let compressed_data = compressed_data.clone();
                            move || Self::decompress_xz(&compressed_data)
                        })
                        .await??;
                        output_file.write_all(&decompressed).await?;
                    }
                }
                Type::Zero => {
                    let size = num_blocks * block_size as u64;
                    let zero_buffer = vec![0u8; 32 * 1024];
                    let mut remaining = size;

                    while remaining > 0 {
                        let write_size = remaining.min(zero_buffer.len() as u64) as usize;
                        output_file.write_all(&zero_buffer[..write_size]).await?;
                        remaining -= write_size as u64;
                    }
                }
                Type::ReplaceBz => {
                    if operation.length > 0 {
                        let compressed_data = reader
                            .read(operation.offset, operation.length as usize)
                            .await?;
                        let _permit = decompression_semaphore.acquire().await.unwrap();
                        let decompressed = tokio::task::spawn_blocking({
                            let compressed_data = compressed_data.clone();
                            move || Self::decompress_bzip2(&compressed_data)
                        })
                        .await??;
                        output_file.write_all(&decompressed).await?;
                    }
                }
                Type::BrotliBsdiff => {
                    if operation.length > 0 {
                        let compressed_data = reader
                            .read(operation.offset, operation.length as usize)
                            .await?;
                        let _permit = decompression_semaphore.acquire().await.unwrap();
                        let decompressed = tokio::task::spawn_blocking({
                            let compressed_data = compressed_data.clone();
                            move || Self::decompress_brotli(&compressed_data)
                        })
                        .await??;
                        output_file.write_all(&decompressed).await?;
                    }
                }
                Type::Zstd => {
                    if operation.length > 0 {
                        let compressed_data = reader
                            .read(operation.offset, operation.length as usize)
                            .await?;
                        let _permit = decompression_semaphore.acquire().await.unwrap();
                        let decompressed = tokio::task::spawn_blocking({
                            let compressed_data = compressed_data.clone();
                            move || Self::decompress_zstd(&compressed_data)
                        })
                        .await??;
                        output_file.write_all(&decompressed).await?;
                    }
                }
                _ => {
                    tracing::debug!("Unhandled operation type: {:?}", op_type);
                }
            }
        }

        Ok(())
    }

    fn decompress_xz(data: &[u8]) -> Result<Vec<u8>> {
        use std::io::Read;
        let mut decoder = xz2::read::XzDecoder::new(data);
        let mut decompressed = Vec::new();
        decoder
            .read_to_end(&mut decompressed)
            .context("Failed to decompress XZ data")?;
        Ok(decompressed)
    }

    fn decompress_brotli(data: &[u8]) -> Result<Vec<u8>> {
        let mut decompressed = Vec::new();
        brotli::BrotliDecompress(&mut std::io::Cursor::new(data), &mut decompressed)
            .map_err(|e| anyhow::anyhow!("Brotli decompression failed: {:?}", e))?;
        Ok(decompressed)
    }

    fn decompress_zstd(data: &[u8]) -> Result<Vec<u8>> {
        zstd::decode_all(data).context("Failed to decompress ZSTD data")
    }

    fn decompress_bzip2(data: &[u8]) -> Result<Vec<u8>> {
        use std::io::Read;
        let mut decoder = bzip2::read::BzDecoder::new(data);
        let mut decompressed = Vec::new();
        decoder
            .read_to_end(&mut decompressed)
            .context("Failed to decompress BZIP2 data")?;
        Ok(decompressed)
    }
}
