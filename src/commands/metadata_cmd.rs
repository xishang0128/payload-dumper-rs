use anyhow::{Context, Result};
use clap::Args;
use std::time::Instant;
use tokio::fs;

use crate::dumper::Dumper;
use crate::file;

#[derive(Args)]
pub struct MetadataArgs {
    payload_file: String,

    #[arg(short, long, default_value = "output")]
    out: String,

    #[arg(short, long)]
    json: bool,
}

pub async fn run(args: MetadataArgs) -> Result<()> {
    let start_time = Instant::now();

    let reader = file::open_file(&args.payload_file)
        .await
        .context("Failed to open payload file")?;

    let dumper = Dumper::new(reader)
        .await
        .context("Failed to create dumper")?;

    let metadata = dumper.extract_metadata().await?;

    fs::create_dir_all(&args.out)
        .await
        .context("Failed to create output directory")?;

    let output_file = if args.json {
        format!("{}/metadata.json", args.out)
    } else {
        format!("{}/metadata.bin", args.out)
    };

    if args.json {
        fs::write(&output_file, &metadata)
            .await
            .context("Failed to write metadata file")?;
    } else {
        fs::write(&output_file, &metadata)
            .await
            .context("Failed to write metadata file")?;
    }

    println!("Metadata extracted to: {}", output_file);

    let elapsed = start_time.elapsed();
    println!("Elapsed time: {:?}", elapsed);

    Ok(())
}
