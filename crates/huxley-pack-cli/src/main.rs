//! `huxley-pack`: the `huxley pack` commands without the server, for pack
//! authors and registry CI (ADR-093).

use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "huxley-pack",
    version,
    about = "Make signing keys, build, sign, inspect and index Huxley packs"
)]
struct Cli {
    #[command(subcommand)]
    command: huxley_pack_cli::PackCommand,
}

fn main() -> anyhow::Result<()> {
    huxley_pack_cli::run(Cli::parse().command)
}
