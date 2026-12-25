mod ai_runner;
mod bridge;
mod cli;
mod mcp;
mod platform;

use std::env;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("bridge");

    let res = match mode {
        "bridge" => bridge::run_bridge().await,
        "mcp" => mcp::run_mcp_stdio().await,
        "cli" => cli::run_cli(&args[1..]).await,
        "--version" | "-V" | "version" => {
            println!("discord-mcp {}", platform::BRIDGE_VERSION);
            Ok(())
        }
        "--help" | "-h" | "help" => {
            println!("discord-mcp {} (pure Rust)", platform::BRIDGE_VERSION);
            println!();
            println!("Usage:");
            println!("  discord-mcp bridge          Run the localhost HTTP/SSE bridge (default)");
            println!("  discord-mcp mcp             Run the 51-tool stdio JSON-RPC 2.0 MCP server");
            println!("  discord-mcp cli <cmd>       Run a CLI command against the local bridge");
            println!("  discord-mcp --version       Show version");
            Ok(())
        }
        other => {
            eprintln!("Unknown subcommand: {other}. Run `discord-mcp --help` for usage.");
            return ExitCode::FAILURE;
        }
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}
