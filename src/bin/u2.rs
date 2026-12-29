//! Minimal `u2` CLI binary (feature `cli`). Mirrors the core subcommands of
//! `python -m uiautomator2`: `init`, `purge`, `current`, `screenshot`,
//! `install`, and `uninstall`.

use std::env;
use std::process::ExitCode;

use uiautomator2::Result;

fn print_usage() {
    eprintln!(
        "Usage: u2 [-s SERIAL] <COMMAND> [ARGS]\n\
         \n\
         Commands:\n\
         \x20 init                        Push u2.apk, start server, and enable AdbKeyboard IME\n\
         \x20 purge                       Remove u2 server files and helper packages\n\
         \x20 current                     Print foreground app info as JSON\n\
         \x20 screenshot [FILENAME]       Save a screenshot (default: screenshot.jpg)\n\
         \x20 shell <CMD...>              Run an adb shell command\n\
         \x20 push <SRC> <DST>            Push a local file to the device\n\
         \x20 pull <SRC> <DST>            Pull a remote file/directory from the device\n\
         \x20 install <PATH_OR_URL>       Install an APK\n\
         \x20 uninstall [--all] [PKG]     Uninstall a package or all third-party packages\n\
         \x20 doctor                      Check adb connectivity, server ping, and IME status\n\
         \x20 version                     Print crate and bundled u2.apk versions"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage_error(msg: &str) -> Result<ExitCode> {
    if !msg.is_empty() {
        eprintln!("error: {msg}");
    }
    print_usage();
    Ok(ExitCode::from(2))
}

async fn run() -> Result<ExitCode> {
    let mut args = env::args().skip(1).peekable();
    let mut serial: Option<String> = None;

    while let Some(arg) = args.peek() {
        if arg == "-s" || arg == "--serial" {
            args.next();
            serial = args.next();
            if serial.is_none() {
                return usage_error("-s/--serial requires a value");
            }
        } else if arg == "-h" || arg == "--help" {
            print_usage();
            return Ok(ExitCode::SUCCESS);
        } else {
            break;
        }
    }

    let Some(cmd) = args.next() else {
        return usage_error("");
    };
    let rest: Vec<String> = args.collect();

    match cmd.as_str() {
        "init" => {
            let d = uiautomator2::connect(serial.as_deref()).await?;
            #[cfg(feature = "input")]
            d.set_input_ime(true).await?;
            println!("initialized {}", d.adb().serial().unwrap_or("device"));
        }
        "purge" => {
            let client = adbutils::AdbClient::default();
            let dev = match serial.as_deref() {
                Some(s) => client.device(s),
                None => client.any_device().await?,
            };
            let _ = dev
                .shell(format!("pkill -f {}", uiautomator2::server::MAIN_CLASS))
                .await;
            let _ = dev.shell("pkill -f com.wetest.uia2.Main").await;
            let apk = uiautomator2::server::remote_apk_path();
            let _ = dev.shell(["rm", "-f", &apk]).await;
            // Only remove our own fallback apk; u2dir may hold files from a custom U2_APK_PATH.
            let _ = dev
                .shell(["rm", "-f", uiautomator2::server::FALLBACK_REMOTE_APK])
                .await;
            if let Some(dir) =
                uiautomator2::server::parent_dir(uiautomator2::server::FALLBACK_REMOTE_APK)
            {
                let _ = dev.shell(["rmdir", dir]).await;
            }
            let _ = dev.shell(["rm", "-f", "/data/local/tmp/u2.jar"]).await;
            for pkg in [
                uiautomator2::server::HELPER_PACKAGE,
                "com.github.uiautomator",
                "com.github.uiautomator.test",
            ] {
                let _ = dev.shell(["pm", "uninstall", pkg]).await;
            }
            println!("purged {}", dev.serial().unwrap_or("device"));
        }
        "current" => {
            let d = uiautomator2::connect(serial.as_deref()).await?;
            let info = d.app_current().await?;
            println!(
                "{}",
                serde_json::json!({
                    "package": info.package,
                    "activity": info.activity,
                    "pid": info.pid,
                })
            );
        }
        "screenshot" => {
            let out = rest.first().map(String::as_str).unwrap_or("screenshot.jpg");
            let d = uiautomator2::connect(serial.as_deref()).await?;
            let img = d.screenshot().await?;
            img.save(out)
                .map_err(|e| uiautomator2::Error::Io(std::io::Error::other(e)))?;
            println!("saved {out}");
        }
        "shell" => {
            if rest.is_empty() {
                return usage_error("shell requires <CMD...>");
            }
            let d = uiautomator2::connect(serial.as_deref()).await?;
            let out = d.shell(rest).await?;
            println!("{out}");
        }
        "push" => {
            if rest.len() < 2 {
                return usage_error("push requires <SRC> <DST>");
            }
            let d = uiautomator2::connect(serial.as_deref()).await?;
            let n = d.push(&rest[0], &rest[1], 0o644).await?;
            println!("pushed {n} bytes to {}", rest[1]);
        }
        "pull" => {
            if rest.len() < 2 {
                return usage_error("pull requires <SRC> <DST>");
            }
            let d = uiautomator2::connect(serial.as_deref()).await?;
            let n = d.pull(&rest[0], &rest[1]).await?;
            println!("pulled {n} bytes to {}", rest[1]);
        }
        "doctor" => {
            let client = adbutils::AdbClient::default();
            let dev = match serial.as_deref() {
                Some(s) => client.device(s),
                None => client.any_device().await?,
            };
            let ser = dev.serial().unwrap_or("unknown");
            let sdk = dev
                .shell(["getprop", "ro.build.version.sdk"])
                .await
                .unwrap_or_default();
            let rel = dev
                .shell(["getprop", "ro.build.version.release"])
                .await
                .unwrap_or_default();
            let alive = uiautomator2::jsonrpc::ping(&dev, uiautomator2::DEFAULT_SERVER_PORT).await;
            println!(
                "device: {ser} (Android {}, SDK {})",
                rel.trim(),
                sdk.trim()
            );
            println!("server_ping: {alive}");
            println!("u2_apk_version: {}", uiautomator2::server::U2_APK_VERSION);
            println!(
                "remote_apk_path: {}",
                uiautomator2::server::remote_apk_path()
            );
            if let Ok(ime) = dev
                .shell(["settings", "get", "secure", "default_input_method"])
                .await
            {
                println!("default_ime: {}", ime.trim());
            }
        }
        "version" => {
            println!(
                "uiautomator2-rs {} (u2.apk {})",
                env!("CARGO_PKG_VERSION"),
                uiautomator2::server::U2_APK_VERSION
            );
        }
        "install" => {
            let Some(target) = rest.first() else {
                return usage_error("install requires <PATH_OR_URL>");
            };
            let d = uiautomator2::connect(serial.as_deref()).await?;
            d.app_install(target).await?;
            println!("installed {target}");
        }
        "uninstall" => {
            let d = uiautomator2::connect(serial.as_deref()).await?;
            if rest.iter().any(|a| a == "--all") {
                let removed = d.app_uninstall_all(&[]).await?;
                println!("uninstalled {} package(s)", removed.len());
            } else if let Some(pkg) = rest.first() {
                let ok = d.app_uninstall(pkg).await?;
                println!("{pkg}: {}", if ok { "uninstalled" } else { "failed" });
            } else {
                return usage_error("uninstall requires --all or <PACKAGE>");
            }
        }
        other => {
            return usage_error(&format!("unknown command '{other}'"));
        }
    }
    Ok(ExitCode::SUCCESS)
}
