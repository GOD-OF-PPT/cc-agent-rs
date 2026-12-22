//! Zero-knowledge ultra-thin relay binary (`cc-relay`, target `x86_64-unknown-linux-musl` < 30 MB RSS).

use cc_relay::{RelayConfig, start_relay_server};
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
struct CliOptions {
    bind: String,
    db_path: PathBuf,
    pwa_dir: Option<PathBuf>,
    auth_token: Option<String>,
    vapid_key: Option<String>,
    print_ready_json: bool,
}

fn parse_cli(args: &[String]) -> Result<CliOptions, String> {
    let mut bind = "127.0.0.1:8443".to_owned();
    let mut db_path = std::env::temp_dir().join("cc-relay-mailbox.redb");
    let mut pwa_dir: Option<PathBuf> = None;
    let mut auth_token: Option<String> = None;
    let mut vapid_key: Option<String> = None;
    let mut print_ready_json = false;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                bind = next_non_empty(args, &mut i, "--bind")?;
            }
            "--db" => {
                db_path = PathBuf::from(next_non_empty(args, &mut i, "--db")?);
            }
            "--pwa-dir" => {
                pwa_dir = Some(PathBuf::from(next_non_empty(args, &mut i, "--pwa-dir")?));
            }
            "--auth-token" => {
                auth_token = Some(next_non_empty(args, &mut i, "--auth-token")?);
            }
            "--vapid-key" => {
                vapid_key = Some(next_non_empty(args, &mut i, "--vapid-key")?);
            }
            "--print-ready-json" => {
                print_ready_json = true;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
        i += 1;
    }

    Ok(CliOptions {
        bind,
        db_path,
        pwa_dir,
        auth_token,
        vapid_key,
        print_ready_json,
    })
}

fn next_non_empty(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    let val = args
        .get(*idx)
        .ok_or_else(|| format!("missing value for {flag}"))?;
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.starts_with("--") {
        return Err(format!("invalid empty value for {flag}"));
    }
    Ok(trimmed.to_owned())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opts = match parse_cli(&args) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("cc-relay error: {err}");
            std::process::exit(2);
        }
    };

    if opts.vapid_key.is_none() {
        eprintln!(
            "[cc-relay] WARN: --vapid-key not supplied; generated ephemeral P-256 VAPID key for this process (set --vapid-key in production)"
        );
    }

    let server = match start_relay_server(RelayConfig {
        bind_addr: opts.bind,
        db_path: opts.db_path,
        pwa_dir: opts.pwa_dir,
        auth_token: opts.auth_token,
        vapid_private_key_b64: opts.vapid_key,
        clock: None,
    })
    .await
    {
        Ok(s) => s,
        Err(err) => {
            eprintln!("cc-relay startup failed: {err}");
            std::process::exit(1);
        }
    };

    if opts.print_ready_json {
        println!(
            "{{\"addr\":\"{}\",\"wsUrl\":\"{}\",\"httpUrl\":\"{}\"}}",
            server.addr(),
            server.ws_url(),
            server.http_base_url()
        );
    } else {
        println!("cc-relay listening on {}", server.addr());
    }

    let _ = tokio::signal::ctrl_c().await;
    server.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_flags_and_rejects_empty_values() {
        let args = vec![
            "cc-relay".into(),
            "--bind".into(),
            "127.0.0.1:0".into(),
            "--db".into(),
            "/tmp/test.redb".into(),
            "--auth-token".into(),
            "tok-123".into(),
            "--print-ready-json".into(),
        ];
        let opts = parse_cli(&args).expect("parse ok");
        assert_eq!(opts.bind, "127.0.0.1:0");
        assert_eq!(opts.auth_token.as_deref(), Some("tok-123"));
        assert!(opts.print_ready_json);

        let bad = vec!["cc-relay".into(), "--bind".into(), "".into()];
        assert!(parse_cli(&bad).is_err());
    }
}
