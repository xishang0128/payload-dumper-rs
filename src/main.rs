use clap::{Parser, Subcommand};
use std::process;

mod commands;
mod dumper;
mod file;
mod metadata;
mod utils;

use commands::*;

#[derive(Parser)]
#[command(author, version, about = "Android OTA payload dumper written in Rust", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Extract(extract::ExtractArgs),
    List(list::ListArgs),
    Metadata(metadata_cmd::MetadataArgs),
    Version,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    let cli = Cli::parse();

    let result = match cli.command {
        Commands::Extract(args) => extract::run(args).await,
        Commands::List(args) => list::run(args).await,
        Commands::Metadata(args) => metadata_cmd::run(args).await,
        Commands::Version => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    };

    if let Err(e) = result {
        eprintln!("Error: {}", e);
        process::exit(1);
    }
}
