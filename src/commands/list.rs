use anyhow::{Context, Result};
use clap::Args;
use std::time::Instant;
use tokio::fs;

use crate::dumper::Dumper;
use crate::file;

#[derive(Args)]
pub struct ListArgs {
    payload_file: String,

    #[arg(short, long, default_value = "output")]
    out: String,

    #[arg(short, long)]
    partitions: Option<String>,

    #[arg(short, long)]
    json: bool,

    #[arg(short, long)]
    save: bool,
}

pub async fn run(args: ListArgs) -> Result<()> {
    let start_time = Instant::now();

    let reader = file::open_file(&args.payload_file)
        .await
        .context("Failed to open payload file")?;

    let dumper = Dumper::new(reader)
        .await
        .context("Failed to create dumper")?;

    let mut partitions_info = dumper.list_partitions_as_map().await?;

    if let Some(ref partition_names) = args.partitions {
        let requested: Vec<&str> = partition_names.split(',').map(|s| s.trim()).collect();
        partitions_info.retain(|name, _| requested.contains(&name.as_str()));
    }

    if args.json {
        let json_output = serde_json::to_string_pretty(&partitions_info)
            .context("Failed to serialize to JSON")?;
        println!("{}", json_output);
    } else {
        println!("Total partitions: {}", partitions_info.len());
        for partition in partitions_info.values() {
            println!("{} ({})", partition.partition_name, partition.size_readable);
        }
    }

    if args.save {
        fs::create_dir_all(&args.out)
            .await
            .context("Failed to create output directory")?;

        let output_file = if args.json {
            format!("{}/partitions_info.json", args.out)
        } else {
            format!("{}/partitions_info.txt", args.out)
        };

        let content = if args.json {
            serde_json::to_string_pretty(&partitions_info).context("Failed to serialize to JSON")?
        } else {
            let mut content = format!("Total partitions: {}\n", partitions_info.len());
            for partition in partitions_info.values() {
                content.push_str(&format!(
                    "{} ({})\n",
                    partition.partition_name, partition.size_readable
                ));
            }
            content
        };

        fs::write(&output_file, content)
            .await
            .context("Failed to write partition info file")?;

        println!("Partition info saved to: {}", output_file);
    }

    if !args.json {
        let elapsed = start_time.elapsed();
        println!("Elapsed time: {:?}", elapsed);
    }

    Ok(())
}
