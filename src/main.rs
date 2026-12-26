//! The command line entry point.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use jdm_auction_radar::catalog_sync;

#[derive(Parser)]
#[command(name = "jdm-auction-radar", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build the make/model catalogue from the sites' model lists.
    Catalog {
        #[command(subcommand)]
        action: CatalogAction,
    },
}

#[derive(Subcommand)]
enum CatalogAction {
    /// Download the model lists and write the catalogue.
    Sync {
        /// Where to write the catalogue.
        #[arg(long, default_value = "catalog/cars.toml")]
        out: PathBuf,
        /// Pause between two requests to the same site, e.g. `4s`.
        #[arg(long, default_value = "4s")]
        spacing: String,
        /// Also save the downloaded model lists here, as JSON.
        #[arg(long)]
        save_raw: Option<PathBuf>,
        /// Build from model lists saved with `--save-raw` instead of
        /// downloading them again.
        #[arg(long)]
        from_raw: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();
    match cli.command {
        Command::Catalog { action } => match action {
            CatalogAction::Sync { out, spacing, save_raw, from_raw } => {
                let spacing = humantime::parse_duration(&spacing)?;
                let makes = std::fs::read_to_string("catalog/makes.toml")?;
                let overrides = std::fs::read_to_string("catalog/overrides.toml")?;
                let (makes, fixes) =
                    catalog_sync::read_catalog_files(&makes, &overrides).map_err(|err| anyhow::anyhow!(err))?;
                let downloaded = match from_raw {
                    Some(path) => serde_json::from_str(&std::fs::read_to_string(path)?)?,
                    None => {
                        println!("Reading model lists from the sites...");
                        let downloaded =
                            catalog_sync::download(&makes, &catalog_sync::SyncSettings { request_spacing: spacing })
                                .await;
                        if let Some(path) = save_raw {
                            std::fs::write(&path, serde_json::to_string_pretty(&downloaded)?)?;
                            println!("Saved the model lists to {}", path.display());
                        }
                        downloaded
                    }
                };
                for (site, make, problem) in &downloaded.problems {
                    println!("  could not read {make} on {site}: {problem}");
                }
                let generated = catalog_sync::generate(&downloaded, &makes, &fixes);
                let total: usize = generated.makes.iter().map(|(_, models)| models.len()).sum();
                println!("{} makes, {total} models", generated.makes.len());
                for text in &generated.unmatched_fixes {
                    println!("  override matched nothing: {text}");
                }
                for text in &generated.renamed {
                    println!("  identifier taken twice: {text}");
                }
                std::fs::write(&out, catalog_sync::to_toml(&generated))?;
                println!("Wrote {}", out.display());
            }
        },
    }
    Ok(())
}
