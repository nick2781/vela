use anyhow::Result;
use clap::Parser;
use vela_cli::Command;

#[derive(Parser)]
#[command(
    name = "vela",
    bin_name = "vela",
    version,
    about = "Command-line interface for Vela network toolbox, traffic analyzer & HTTPS debugger"
)]
struct Cli {
    /// Output machine-readable JSON (for scripts & AI agents).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    vela_cli::run(cli.command, cli.json)
}
