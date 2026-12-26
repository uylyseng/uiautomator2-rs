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
         \x20 install <PATH_OR_URL>       Install an APK\n\
         \x20 uninstall [--all] [PKG]     Uninstall a package or all third-party packages"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let mut args = env::args().skip(1).peekable();
    let mut serial: Option<String> = None;

    while let Some(arg) = args.peek() {
        if arg == "-s" || arg == "--serial" {
            args.next();
            serial = args.next();
            if serial.is_none() {
                eprintln!("error: -s/--serial requires a value");
                print_usage();
                std::process::exit(2);
            }
        } else if arg == "-h" || arg == "--help" {
            print_usage();
            return Ok(());
        } else {
            break;
        }
    }

    let Some(cmd) = args.next() else {
        print_usage();
        std::process::exit(2);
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
            let _ = dev.shell("pkill -f com.github.uiautomator2.Console").await;
            let _ = dev.shell("pkill -f com.wetest.uia2.Main").await;
            let apk = uiautomator2::server::remote_apk_path();
            let _ = dev.shell(["rm", "-f", &apk]).await;
            let _ = dev.shell(["rm", "-f", "/data/local/tmp/u2.jar"]).await;
            for pkg in [
                "com.github.uiautomator2",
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
        "install" => {
            let Some(target) = rest.first() else {
                eprintln!("error: install requires <PATH_OR_URL>");
                std::process::exit(2);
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
                eprintln!("error: uninstall requires --all or <PACKAGE>");
                std::process::exit(2);
            }
        }
        other => {
            eprintln!("error: unknown command '{other}'");
            print_usage();
            std::process::exit(2);
        }
    }
    Ok(())
}
