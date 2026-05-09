use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(version, about = "Асинхронный Instagram клиент на Rust")]
pub struct Cli {
    pub url: String,

    #[arg(short, long)]
    pub output: Option<PathBuf>,

    #[arg(long)]
    pub skip_check: bool,

    #[arg(long)]
    pub output_root: Option<PathBuf>,

    #[arg(long = "config")]
    pub config_path: Option<PathBuf>,
}
