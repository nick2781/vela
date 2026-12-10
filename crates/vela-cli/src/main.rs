use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser};
use vela_cli::Command;

#[derive(Parser)]
#[command(
    name = "vela",
    bin_name = "vela",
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
    let version = vela_cli::cli_version_label();
    let matches = Cli::command().version(version).get_matches();
    let cli = Cli::from_arg_matches(&matches)?;
    vela_cli::run(cli.command, cli.json)
}
