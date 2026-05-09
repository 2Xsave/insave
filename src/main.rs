use anyhow::Result;
use clap::Parser;
use insave_core::{cli::Cli, execute_download, DownloadRequest};

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let request = DownloadRequest {
        url: cli.url,
        output: cli.output,
        skip_check: cli.skip_check,
        output_root: cli.output_root,
        config_path: cli.config_path,
        runtime_config: None,
        max_size_mb: None,
    };

    let outcome = execute_download(request).await?;

    println!(
        "Медиа: {} / автор: {} / id: {}",
        outcome.metadata.media_type, outcome.metadata.author, outcome.metadata.post_id
    );
    for asset in &outcome.assets {
        println!("Сохранено: {}", asset.display());
    }
    println!("Метаданные: {}", outcome.metadata_path.display());
    Ok(())
}
