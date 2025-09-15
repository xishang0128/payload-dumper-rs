use anyhow::{Context, Result};
use prost::Message;
use std::collections::HashMap;

include!(concat!(env!("OUT_DIR"), "/chromeos_update_engine.rs"));

use crate::file::Reader;
use crate::utils::format_size;

#[derive(Debug, Clone)]
pub struct Operation {
    pub operation: InstallOperation,
    pub offset: u64,
    pub length: u64,
}

#[derive(Debug, Clone)]
pub struct PartitionWithOps {
    pub partition: PartitionUpdate,
    pub operations: Vec<Operation>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ExtractedPartitionInfo {
    pub partition_name: String,
    pub size_in_blocks: u64,
    pub size_in_bytes: u64,
    pub size_readable: String,
    pub hash: String,
}

#[derive(Debug, Clone)]
pub struct PayloadMetadata {
    pub manifest: DeltaArchiveManifest,
    pub data_offset: u64,
    pub block_size: u32,
}

impl PayloadMetadata {
    pub async fn parse(reader: &dyn Reader, base_offset: u64) -> Result<Self> {
        let header_len = 4 + 8 + 8 + 4;
        let header_buffer = reader
            .read(base_offset, header_len)
            .await
            .context("Failed to read payload header")?;

        if header_buffer.len() != header_len {
            return Err(anyhow::anyhow!("Insufficient data for header"));
        }

        let magic = std::str::from_utf8(&header_buffer[0..4]).context("Invalid magic bytes")?;
        if magic != "CrAU" {
            return Err(anyhow::anyhow!("Invalid magic: {}", magic));
        }

        let file_format_version = u64::from_be_bytes([
            header_buffer[4],
            header_buffer[5],
            header_buffer[6],
            header_buffer[7],
            header_buffer[8],
            header_buffer[9],
            header_buffer[10],
            header_buffer[11],
        ]);

        if file_format_version != 2 {
            return Err(anyhow::anyhow!(
                "Unsupported file format version: {}",
                file_format_version
            ));
        }

        let manifest_size = u64::from_be_bytes([
            header_buffer[12],
            header_buffer[13],
            header_buffer[14],
            header_buffer[15],
            header_buffer[16],
            header_buffer[17],
            header_buffer[18],
            header_buffer[19],
        ]);

        let metadata_signature_size = u32::from_be_bytes([
            header_buffer[20],
            header_buffer[21],
            header_buffer[22],
            header_buffer[23],
        ]);

        let mut fp = base_offset + header_len as u64;

        let manifest_data = reader
            .read(fp, manifest_size as usize)
            .await
            .context("Failed to read manifest data")?;
        fp += manifest_size;

        fp += metadata_signature_size as u64;

        let manifest =
            DeltaArchiveManifest::decode(&manifest_data[..]).context("Failed to parse manifest")?;

        let block_size = manifest.block_size.unwrap_or(4096);

        Ok(Self {
            manifest,
            data_offset: fp,
            block_size,
        })
    }

    pub fn get_partitions(&self) -> Vec<ExtractedPartitionInfo> {
        self.manifest
            .partitions
            .iter()
            .map(|partition| {
                let mut size_in_blocks = 0u64;
                for operation in &partition.operations {
                    for extent in &operation.dst_extents {
                        size_in_blocks += extent.num_blocks.unwrap_or(0);
                    }
                }

                let size_in_bytes = size_in_blocks * self.block_size as u64;
                let size_readable = format_size(size_in_bytes);

                let hash = partition
                    .new_partition_info
                    .as_ref()
                    .and_then(|info| info.hash.as_ref())
                    .map(|hash_bytes| hex::encode(hash_bytes))
                    .unwrap_or_default();

                ExtractedPartitionInfo {
                    partition_name: partition.partition_name.clone(),
                    size_in_blocks,
                    size_in_bytes,
                    size_readable,
                    hash,
                }
            })
            .collect()
    }

    pub fn get_partitions_map(&self) -> HashMap<String, ExtractedPartitionInfo> {
        self.get_partitions()
            .into_iter()
            .map(|info| (info.partition_name.clone(), info))
            .collect()
    }

    pub fn get_partitions_with_ops(&self) -> Vec<PartitionWithOps> {
        self.manifest
            .partitions
            .iter()
            .map(|partition| {
                let operations = partition
                    .operations
                    .iter()
                    .map(|operation| Operation {
                        operation: operation.clone(),
                        offset: self.data_offset + operation.data_offset.unwrap_or(0),
                        length: operation.data_length.unwrap_or(0),
                    })
                    .collect();

                PartitionWithOps {
                    partition: partition.clone(),
                    operations,
                }
            })
            .collect()
    }

    pub fn get_partition_size_in_bytes(&self, partition: &PartitionUpdate) -> u64 {
        let mut size_in_blocks = 0u64;
        for operation in &partition.operations {
            for extent in &operation.dst_extents {
                size_in_blocks += extent.num_blocks.unwrap_or(0);
            }
        }
        size_in_blocks * self.block_size as u64
    }
}
