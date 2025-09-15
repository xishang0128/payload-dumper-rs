use anyhow::{Context, Result};
use clap::Args;
use dialoguer::{theme::ColorfulTheme, MultiSelect};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::fs;

use crate::dumper::{
    Dumper, ProgressCallback, ProgressInfo, VerificationResult, VerificationStatus,
};
use crate::file;

#[derive(Args)]
pub struct ExtractArgs {
    payload_file: String,

    #[arg(short, long, default_value = "output")]
    out: String,

    #[arg(short, long)]
    partitions: Option<String>,

    #[arg(short, long)]
    all: bool,

    #[arg(short = 'c', long, default_value = "0")]
    cpu_count: usize,

    #[arg(short = 'v', long)]
    verify: bool,
}

pub async fn run(args: ExtractArgs) -> Result<()> {
    let start_time = Instant::now();

    println!("Opening payload file: {}", args.payload_file);
    let reader = file::open_file(&args.payload_file)
        .await
        .context("Failed to open payload file")?;

    let dumper = if args.cpu_count > 0 {
        Dumper::new_with_cpu_count(reader, args.cpu_count)
            .await
            .context("Failed to create dumper")?
    } else {
        Dumper::new(reader)
            .await
            .context("Failed to create dumper")?
    };

    fs::create_dir_all(&args.out)
        .await
        .context("Failed to create output directory")?;

    let partition_names = get_partition_names(&args, &dumper).await?;

    let multi_progress = Arc::new(MultiProgress::new());
    let progress_bars: Arc<tokio::sync::Mutex<HashMap<String, ProgressBar>>> =
        Arc::new(tokio::sync::Mutex::new(HashMap::new()));

    let progress_callback: ProgressCallback = {
        let multi_progress = Arc::clone(&multi_progress);
        let progress_bars = Arc::clone(&progress_bars);

        Box::new(move |progress_info: ProgressInfo| {
            let multi_progress = Arc::clone(&multi_progress);
            let progress_bars = Arc::clone(&progress_bars);

            tokio::spawn(async move {
                let mut bars = progress_bars.lock().await;

                if !bars.contains_key(&progress_info.partition_name) {
                    let pb =
                        multi_progress.add(ProgressBar::new(progress_info.total_operations as u64));
                    pb.set_style(
                        ProgressStyle::default_bar()
                            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg}")
                            .unwrap()
                            .progress_chars("#>-"),
                    );
                    pb.set_message(format!(
                        "[{}]({})",
                        progress_info.partition_name, progress_info.size_readable
                    ));
                    bars.insert(progress_info.partition_name.clone(), pb);
                }

                if let Some(pb) = bars.get(&progress_info.partition_name) {
                    pb.set_position(progress_info.completed_ops as u64);
                    if progress_info.completed_ops >= progress_info.total_operations {
                        pb.finish_with_message(format!("✓ {}", progress_info.partition_name));

                        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                        multi_progress.remove(pb);
                        bars.remove(&progress_info.partition_name);
                    }
                }
            });
        })
    };

    let cpu_count = if args.cpu_count == 0 {
        num_cpus::get()
    } else {
        args.cpu_count
    };

    let progress_callback_clone = {
        let multi_progress = Arc::clone(&multi_progress);
        let progress_bars = Arc::clone(&progress_bars);

        Box::new(move |progress_info: ProgressInfo| {
            let multi_progress = Arc::clone(&multi_progress);
            let progress_bars = Arc::clone(&progress_bars);

            tokio::spawn(async move {
                let mut bars = progress_bars.lock().await;

                if !bars.contains_key(&progress_info.partition_name) {
                    let pb =
                        multi_progress.add(ProgressBar::new(progress_info.total_operations as u64));
                    pb.set_style(
                        ProgressStyle::default_bar()
                            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg}")
                            .unwrap()
                            .progress_chars("#>-"),
                    );
                    pb.set_message(format!(
                        "[{}]({})",
                        progress_info.partition_name, progress_info.size_readable
                    ));
                    bars.insert(progress_info.partition_name.clone(), pb);
                }

                if let Some(pb) = bars.get(&progress_info.partition_name) {
                    pb.set_position(progress_info.completed_ops as u64);
                    if progress_info.completed_ops >= progress_info.total_operations {
                        pb.finish_with_message(format!("✓ {}", progress_info.partition_name));

                        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                        multi_progress.remove(pb);
                        bars.remove(&progress_info.partition_name);
                    }
                }
            });
        })
    };

    dumper
        .extract_partitions_with_strategy(
            &args.out,
            &partition_names,
            cpu_count,
            Some(progress_callback),
        )
        .await
        .context("Failed to extract partitions")?;

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let elapsed = start_time.elapsed();
    println!("✓ Extraction completed");
    println!("Elapsed time: {:?}", elapsed);

    if args.verify {
        println!("\n🔍 Starting verification...");
        let verify_start = std::time::Instant::now();

        let results = dumper
            .verify_partitions(&args.out, &partition_names, Some(progress_callback_clone))
            .await
            .context("Failed to verify partitions")?;

        let verify_elapsed = verify_start.elapsed();
        print_verification_results(&results);
        println!("Verification time: {:?}", verify_elapsed);
    }

    Ok(())
}

async fn get_partition_names(args: &ExtractArgs, dumper: &Dumper) -> Result<Vec<String>> {
    if args.all {
        return Ok(vec![]);
    }

    if let Some(ref partitions) = args.partitions {
        let partitions = partitions.trim();
        if partitions.to_lowercase() == "all" {
            return Ok(vec![]);
        }

        return Ok(partitions
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect());
    }

    select_partitions_interactively(dumper).await
}

async fn select_partitions_interactively(dumper: &Dumper) -> Result<Vec<String>> {
    let partitions = dumper.list_partitions().await?;

    if partitions.is_empty() {
        return Err(anyhow::anyhow!("No partitions found"));
    }

    let options: Vec<String> = partitions
        .iter()
        .enumerate()
        .map(|(i, partition)| {
            format!(
                "{}. {} ({})",
                i + 1,
                partition.partition_name,
                partition.size_readable
            )
        })
        .collect();

    let selections = MultiSelect::with_theme(&ColorfulTheme::default())
        .with_prompt("Select partitions to extract:")
        .items(&options)
        .interact()
        .context("Selection cancelled")?;

    let selected_partitions: Vec<String> = selections
        .into_iter()
        .map(|i| partitions[i].partition_name.clone())
        .collect();

    if selected_partitions.is_empty() {
        return Err(anyhow::anyhow!("No partitions selected"));
    }

    Ok(selected_partitions)
}

fn print_verification_results(results: &[VerificationResult]) {
    let mut passed = 0;
    let mut failed = 0;
    let mut errors = 0;
    let mut skipped = 0;

    for result in results {
        match result.status {
            VerificationStatus::Passed => {
                println!("✅ {} - PASSED", result.partition_name);
                passed += 1;
            }
            VerificationStatus::Failed => {
                println!("❌ {} - FAILED", result.partition_name);
                println!("   Expected: {}", result.expected_hash);
                println!("   Actual:   {}", result.actual_hash);
                failed += 1;
            }
            VerificationStatus::Error => {
                println!("⚠️  {} - ERROR: {}", result.partition_name, result.message);
                errors += 1;
            }
            VerificationStatus::Skipped => {
                println!(
                    "⏸️  {} - SKIPPED: {}",
                    result.partition_name, result.message
                );
                skipped += 1;
            }
        }
    }

    println!("\n📊 Verification Summary:");
    println!("   Passed:  {}", passed);
    println!("   Failed:  {}", failed);
    println!("   Errors:  {}", errors);
    println!("   Skipped: {}", skipped);
    println!("   Total:   {}", results.len());

    if failed > 0 {
        println!(
            "\n⚠️  Warning: {} partition(s) failed verification!",
            failed
        );
    }
}
