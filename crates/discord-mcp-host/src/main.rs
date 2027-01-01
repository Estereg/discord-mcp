mod ai_runner;
mod bridge;
mod cli;
mod discord_reads;
mod expressions;
mod mcp;
mod mcp_http;
mod phoenix_client;
mod platform;
mod resource_subscriptions;
mod speech;

use std::env;
use std::process::ExitCode;

#[derive(Default)]
struct McpFlags {
    toolsets: Option<String>,
    compact_schemas: bool,
    show_help: bool,
}

impl McpFlags {
    fn into_options(self) -> mcp::McpOptions {
        mcp::McpOptions {
            toolsets: self.toolsets,
            compact_schemas: self.compact_schemas,
        }
    }
}

fn parse_mcp_flags(args: &[String]) -> Result<McpFlags, String> {
    let mut flags = McpFlags::default();
    let mut iter = args.iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(key, val)| (key, Some(val)));
        match flag {
            "-h" | "--help" if inline.is_none() => flags.show_help = true,
            "--compact-schemas" if inline.is_none() => flags.compact_schemas = true,
            "--toolset" => {
                let value = inline
                    .or_else(|| iter.next())
                    .ok_or("Missing value for --toolset (for example core,messages,guilds)")?;
                mcp::parse_toolsets_csv(value)?;
                flags.toolsets = Some(value.to_owned());
            }
            _ => {
                return Err(format!(
                    "Unknown flag: {arg}. Supported: --toolset <csv>, --compact-schemas, --help"
                ));
            }
        }
    }
    Ok(flags)
}

fn format_help() -> String {
    format!(
        "discord-mcp {} (pure Rust: Discord Phoenix + Sunbird)\n\n\
        Usage:\n\
          discord-mcp bridge                               Run the localhost HTTP/SSE bridge (default)\n\
          discord-mcp mcp [options]                        Run the stdio JSON-RPC 2.0 MCP server\n\
          discord-mcp mcp-http [options]                   Run the Streamable HTTP MCP server on loopback\n\
          discord-mcp cli <cmd>                            Run a CLI command against the local bridge\n\
          discord-mcp doctor                               Diagnose setup, bridge health, and Sunbird runtime\n\
          discord-mcp --version                            Show version\n\n\
        MCP Options:\n\
          --toolset <csv>                                  Filter tools by category (e.g. core,messages,guilds)\n\
          --compact-schemas                                Omit property descriptions to reduce LLM context",
        platform::BRIDGE_VERSION
    )
}

fn has_help_flag(args: &[String]) -> bool {
    args.iter().any(|a| matches!(a.as_str(), "-h" | "--help"))
}

async fn run_args(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (mode, rest) = args
        .split_first()
        .map_or(("bridge", &[][..]), |(head, tail)| (head.as_str(), tail));

    match mode {
        "bridge" if has_help_flag(rest) => {
            println!("{}", format_help());
            Ok(())
        }
        "bridge" => bridge::run_bridge().await,
        "mcp" | "mcp-http" => {
            let flags = parse_mcp_flags(rest)?;
            if flags.show_help {
                println!("{}", format_help());
                return Ok(());
            }
            let options = flags.into_options();
            if mode == "mcp" {
                mcp::run_mcp_stdio_with_options(options).await
            } else {
                mcp_http::run_mcp_http_with_options(options).await
            }
        }
        "cli" => cli::run_cli(rest).await,
        "doctor" => cli::run_doctor().await,
        "--version" | "-V" | "version" => {
            println!("discord-mcp {}", platform::BRIDGE_VERSION);
            Ok(())
        }
        "--help" | "-h" | "help" => {
            println!("{}", format_help());
            Ok(())
        }
        other => {
            Err(format!("Unknown subcommand: {other}. Run `discord-mcp --help` for usage.").into())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run_args(&args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mcp_flags_and_formats_help() {
        assert!(format_help().contains("--toolset"));
        assert!(format_help().contains("doctor"));
        assert!(!format_help().contains("--profile"));
        assert!(!format_help().contains("gateway"));
        let with_toolset = parse_mcp_flags(&[
            "--toolset".into(),
            "core,messages".into(),
            "--compact-schemas".into(),
        ])
        .unwrap();
        assert_eq!(with_toolset.toolsets.as_deref(), Some("core,messages"));
        assert!(with_toolset.compact_schemas);
        assert!(parse_mcp_flags(&["--toolset=core".into()])
            .unwrap()
            .toolsets
            .is_some());
        assert!(parse_mcp_flags(&["--help".into()]).unwrap().show_help);
        assert!(parse_mcp_flags(&["--toolset".into()]).is_err());
        assert!(parse_mcp_flags(&["--toolset=bogus".into()]).is_err());
        assert!(parse_mcp_flags(&["--unknown".into()]).is_err());
    }
}
