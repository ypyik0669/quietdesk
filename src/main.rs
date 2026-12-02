#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod automatic;
mod engine;
mod model;
mod platform;
mod server;
mod storage;
mod visual;

use std::sync::{Arc, Mutex};

use crate::platform::{check_single_instance_or_activate, start_platform};
use crate::server::{bind_local_server, generate_session_token, spawn_server_thread};
use crate::storage::AppState;

struct CliOptions {
    silent: bool,
    dry_run: bool,
    portable: bool,
    port: u16,
    print_url: bool,
}

fn parse_cli() -> CliOptions {
    let mut opts = CliOptions {
        silent: false,
        dry_run: false,
        portable: false,
        port: 0,
        print_url: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--silent" | "--no-ui" => opts.silent = true,
            "--dry-run" => opts.dry_run = true,
            "--portable" => opts.portable = true,
            "--print-url" => opts.print_url = true,
            "--port" => {
                if let Some(p) = args.next().and_then(|v| v.parse::<u16>().ok()) {
                    opts.port = p;
                }
            }
            "--help" | "-h" => {
                println!(
                    "QuietDesk v{} - Non-intrusive Windows popup & in-app overlay auto-dismisser\n\
                     Options:\n\
                     --silent, --no-ui   Start minimized to system tray without opening dashboard\n\
                     --dry-run           Start in observation mode (log matches without closing)\n\
                     --portable          Store config and rules beside executable in quietdesk-data/\n\
                     --port <PORT>       Bind local dashboard HTTP server to a specific localhost port\n\
                     --print-url         Print local dashboard URL to stdout", env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            _ => {}
        }
    }
    opts
}

fn main() {
    let opts = parse_cli();

    if !check_single_instance_or_activate() {
        return;
    }

    let simulation_mode = !cfg!(windows);
    let mut initial_state = AppState::load(opts.portable, simulation_mode);
    if opts.dry_run {
        initial_state.config.dry_run = true;
    }
    let state = Arc::new(Mutex::new(initial_state));

    let (listener, port) = match bind_local_server(opts.port) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("QuietDesk startup error: {}", err);
            std::process::exit(1);
        }
    };

    let token = generate_session_token();
    let dashboard_url = format!("http://127.0.0.1:{}/?token={}", port, token);

    if opts.print_url || simulation_mode {
        println!("QuietDesk Dashboard: {}", dashboard_url);
    }

    let (platform_handle, platform_runner) =
        start_platform(state.clone(), dashboard_url.clone(), !opts.silent);

    spawn_server_thread(listener, port, token, state, platform_handle);

    // Runs Win32 system tray + WinEventHook loop on Windows, or clean wait loop in simulator
    platform_runner();
}
