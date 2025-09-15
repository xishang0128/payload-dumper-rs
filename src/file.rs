use anyhow::{Context, Result};
use bytes::Bytes;
use reqwest::Client;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

async fn get_http_client() -> Client {
    let user_agent = format!("{}/{}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
    Client::builder()
        .user_agent(&user_agent)
        .build()
        .expect("Failed to create HTTP client")
}

#[async_trait::async_trait]
pub trait Reader: Send + Sync {
    async fn read(&self, offset: u64, length: usize) -> Result<Bytes>;
    async fn size(&self) -> Result<u64>;
}

pub struct LocalFile {
    path: Arc<String>,
}

impl LocalFile {
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path_str = path.as_ref().to_string_lossy().to_string();
        Ok(Self {
            path: Arc::new(path_str),
        })
    }
}

#[async_trait::async_trait]
impl Reader for LocalFile {
    async fn read(&self, offset: u64, length: usize) -> Result<Bytes> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let mut file =
                File::open(&*path).with_context(|| format!("Failed to open file: {}", path))?;

            file.seek(SeekFrom::Start(offset))
                .with_context(|| "Failed to seek in file")?;

            let mut buffer = vec![0u8; length];
            file.read_exact(&mut buffer)
                .with_context(|| "Failed to read from file")?;

            Ok(Bytes::from(buffer))
        })
        .await
        .with_context(|| "Task join error")?
    }

    async fn size(&self) -> Result<u64> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let metadata = std::fs::metadata(&*path)
                .with_context(|| format!("Failed to get file metadata: {}", path))?;
            Ok(metadata.len())
        })
        .await
        .with_context(|| "Task join error")?
    }
}

pub struct HttpFile {
    url: String,
    client: Client,
    content_length: Option<u64>,
}

impl HttpFile {
    pub async fn new(url: String) -> Result<Self> {
        let client = get_http_client().await;

        let response = client
            .head(&url)
            .send()
            .await
            .with_context(|| format!("Failed to send HEAD request to: {}", url))?;

        if !response.status().is_success() {
            return Err(anyhow::anyhow!("HTTP error: {}", response.status()));
        }

        let content_length = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());

        Ok(Self {
            url,
            client,
            content_length,
        })
    }
}

#[async_trait::async_trait]
impl Reader for HttpFile {
    async fn read(&self, offset: u64, length: usize) -> Result<Bytes> {
        let end_offset = offset + length as u64 - 1;
        let range = format!("bytes={}-{}", offset, end_offset);

        let response = self
            .client
            .get(&self.url)
            .header(reqwest::header::RANGE, range)
            .send()
            .await
            .with_context(|| format!("Failed to send range request to: {}", self.url))?;

        if !response.status().is_success()
            && response.status() != reqwest::StatusCode::PARTIAL_CONTENT
        {
            return Err(anyhow::anyhow!("HTTP error: {}", response.status()));
        }

        let bytes = response
            .bytes()
            .await
            .with_context(|| "Failed to read response body")?;

        Ok(bytes)
    }

    async fn size(&self) -> Result<u64> {
        if let Some(size) = self.content_length {
            Ok(size)
        } else {
            Err(anyhow::anyhow!("Content length not available"))
        }
    }
}

pub async fn open_file(path: &str) -> Result<Box<dyn Reader>> {
    if path.starts_with("http://") || path.starts_with("https://") {
        let http_file = HttpFile::new(path.to_string()).await?;
        Ok(Box::new(http_file))
    } else {
        let local_file = LocalFile::new(path)?;
        Ok(Box::new(local_file))
    }
}
