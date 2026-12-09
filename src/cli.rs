use std::path::PathBuf;

use clap::Parser;

#[derive(Parser)]
#[command(version = concat!(env!("CARGO_PKG_VERSION"), " (", env!("LIVESPLIT_REVISION"), ")"), about, long_about = None)]
pub struct Cli {
    /// Split file to open. If not given, takes it from config file (the last one used)
    pub splits: Option<PathBuf>,

    /// Autosplitter file to open. If not given, takes it from config file (the last one used)
    #[arg(short, long, value_name = "FILE")]
    pub autosplitter: Option<PathBuf>,

    /// Layout file to open. If not given, takes it from config file (the last one used)
    #[arg(short, long, value_name = "FILE")]
    pub layout: Option<PathBuf>,

    /// Enable the local control server for the MCP bridge.
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub server_port: Option<u16>,

    /// Keep autosplitter updates suspended until manual Start or Resume.
    #[arg(long)]
    pub defer_autosplitter: bool,
}
