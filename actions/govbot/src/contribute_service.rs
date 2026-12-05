//! `govbot contribute service install|uninstall`: run `contribute run --daemon` in the background.
//!
//! Linux: a systemd *user* unit (`~/.config/systemd/user/govbot-contribute.service`): no root, runs
//! as the volunteer, at low CPU and IO priority. On a server it keeps running after logout only
//! with lingering (`sudo loginctl enable-linger $USER`); install says so when it is off.
//! macOS: a launchd agent (`~/Library/LaunchAgents/org.getgovbot.contribute.plist`), background
//! process type, low priority IO, logs in the contribute folder.
//! Windows: not here; the `windows` team owns the scheduled task.

use anyhow::{anyhow, bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const UNIT_NAME: &str = "govbot-contribute.service";
pub const LAUNCHD_LABEL: &str = "org.getgovbot.contribute";

#[derive(clap::Subcommand, Debug)]
pub enum ServiceCommand {
    /// Write the service file for `contribute run --daemon` with these settings, and start it
    Install {
        #[arg(long, default_value = "govbot_data/contribute")]
        home: PathBuf,
        /// The signed work list file, or the intake's URL
        #[arg(long)]
        work: String,
        #[arg(long)]
        keyring: PathBuf,
        /// The intake's URL, or a local folder
        #[arg(long)]
        intake: String,
        #[arg(long, default_value_t = 24)]
        every_hours: u64,
        #[arg(long, default_value_t = 15)]
        poll_minutes: u64,
        /// Print the service file instead of writing and starting it
        #[arg(long)]
        print: bool,
    },
    /// Stop the service and remove its file
    Uninstall,
}

/// The daemon's command line, all paths absolute (a service does not start in your folder).
pub fn daemon_args(exe: &Path, home: &Path, work: &str, keyring: &Path, intake: &str, every_hours: u64, poll_minutes: u64) -> Vec<String> {
    vec![
        exe.display().to_string(), "contribute".into(), "run".into(), "--daemon".into(),
        "--home".into(), home.display().to_string(),
        "--work".into(), work.to_string(),
        "--keyring".into(), keyring.display().to_string(),
        "--intake".into(), intake.to_string(),
        "--every-hours".into(), every_hours.to_string(),
        "--poll-minutes".into(), poll_minutes.to_string(),
    ]
}

/// One argument quoted for a systemd ExecStart= line. Refuses characters systemd would read as
/// something else rather than trying to escape every case.
pub fn systemd_quote(arg: &str) -> Result<String> {
    if arg.chars().any(|c| c.is_control() || c == '"' || c == '\\' || c == '$' || c == '%' || c == '\'') {
        bail!("{arg:?} has a character a systemd unit can't hold safely; use a plainer path");
    }
    Ok(if arg.contains(' ') { format!("\"{arg}\"") } else { arg.to_string() })
}

pub fn systemd_unit(args: &[String]) -> Result<String> {
    let exec = args.iter().map(|a| systemd_quote(a)).collect::<Result<Vec<_>>>()?.join(" ");
    Ok(format!(
        "[Unit]\n\
         Description=Govbot contribute: scrape legislatures for govbot on this computer\n\
         Documentation=https://github.com/chihacknight/govbot\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exec}\n\
         Restart=on-failure\n\
         RestartSec=300\n\
         Nice=10\n\
         IOSchedulingClass=idle\n\
         CPUWeight=20\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    ))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn launchd_plist(args: &[String], home: &Path) -> String {
    let program: String = args.iter().map(|a| format!("    <string>{}</string>\n", xml_escape(a))).collect();
    let log = xml_escape(&home.join("daemon.log").display().to_string());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCHD_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{program}  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ThrottleInterval</key>
  <integer>300</integer>
  <key>ProcessType</key>
  <string>Background</string>
  <key>LowPriorityIO</key>
  <true/>
  <key>Nice</key>
  <integer>10</integer>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    )
}

fn user_home() -> Result<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| anyhow!("HOME is not set"))
}

fn service_file() -> Result<PathBuf> {
    let h = user_home()?;
    if cfg!(target_os = "macos") {
        Ok(h.join("Library/LaunchAgents").join(format!("{LAUNCHD_LABEL}.plist")))
    } else if cfg!(target_os = "linux") {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| h.join(".config"));
        Ok(config.join("systemd/user").join(UNIT_NAME))
    } else {
        bail!("`contribute service` covers Linux (systemd) and macOS (launchd); on Windows use the scheduled task from the Windows setup")
    }
}

fn absolute(p: &Path) -> Result<PathBuf> {
    fs::canonicalize(p).with_context(|| format!("{} does not exist", p.display()))
}

/// A local path argument made absolute; a URL is left as it is.
fn absolute_or_url(s: &str) -> Result<String> {
    if s.starts_with("https://") || s.starts_with("http://") {
        Ok(s.to_string())
    } else {
        Ok(absolute(Path::new(s))?.display().to_string())
    }
}

fn sh(cmd: &str, args: &[&str]) -> Result<()> {
    let st = Command::new(cmd).args(args).status().with_context(|| format!("running {cmd}"))?;
    if !st.success() {
        bail!("{cmd} {} failed ({st})", args.join(" "));
    }
    Ok(())
}

pub fn run(cmd: ServiceCommand) -> Result<()> {
    match cmd {
        ServiceCommand::Install { home, work, keyring, intake, every_hours, poll_minutes, print } => {
            let home = absolute(&home).context("run `govbot contribute init` first")?;
            crate::contribute::worker_key(&home)?;
            let args = daemon_args(
                &std::env::current_exe()?, &home, &absolute_or_url(&work)?, &absolute(&keyring)?,
                &absolute_or_url(&intake)?, every_hours, poll_minutes,
            );
            let mac = cfg!(target_os = "macos");
            let text = if mac { launchd_plist(&args, &home) } else { systemd_unit(&args)? };
            if print {
                print!("{text}");
                return Ok(());
            }
            let file = service_file()?;
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(&file, &text)?;
            println!("wrote {}", file.display());
            if mac {
                let uid = String::from_utf8(Command::new("id").arg("-u").output()?.stdout)?.trim().to_string();
                let _ = Command::new("launchctl").args(["bootout", &format!("gui/{uid}/{LAUNCHD_LABEL}")]).status();
                sh("launchctl", &["bootstrap", &format!("gui/{uid}"), &file.display().to_string()])?;
            } else {
                sh("systemctl", &["--user", "daemon-reload"])?;
                sh("systemctl", &["--user", "enable", "--now", UNIT_NAME])?;
                let linger = Command::new("loginctl")
                    .args(["show-user", &std::env::var("USER").unwrap_or_default(), "-p", "Linger"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "Linger=yes")
                    .unwrap_or(false);
                if !linger {
                    println!("note: it stops when you log out. To keep it running (servers): sudo loginctl enable-linger $USER");
                }
            }
            println!("started; see `govbot contribute status --home {}`", home.display());
            Ok(())
        }
        ServiceCommand::Uninstall => {
            let file = service_file()?;
            if cfg!(target_os = "macos") {
                let uid = String::from_utf8(Command::new("id").arg("-u").output()?.stdout)?.trim().to_string();
                let _ = Command::new("launchctl").args(["bootout", &format!("gui/{uid}/{LAUNCHD_LABEL}")]).status();
            } else {
                let _ = Command::new("systemctl").args(["--user", "disable", "--now", UNIT_NAME]).status();
            }
            if file.exists() {
                fs::remove_file(&file)?;
                println!("removed {}", file.display());
            }
            if !cfg!(target_os = "macos") {
                let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).status();
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> Vec<String> {
        daemon_args(
            Path::new("/usr/local/bin/govbot"), Path::new("/home/v/govbot data/contribute"),
            "https://intake.getgovbot.org", Path::new("/home/v/keyring.json"), "https://intake.getgovbot.org", 24, 15,
        )
    }

    #[test]
    fn systemd_unit_runs_the_daemon_at_low_priority() {
        let u = systemd_unit(&args()).unwrap();
        assert!(u.contains("ExecStart=/usr/local/bin/govbot contribute run --daemon --home \"/home/v/govbot data/contribute\" --work https://intake.getgovbot.org"));
        assert!(u.contains("Nice=10") && u.contains("IOSchedulingClass=idle") && u.contains("Restart=on-failure"));
        assert!(u.contains("WantedBy=default.target"));
    }

    #[test]
    fn systemd_refuses_what_it_cannot_quote() {
        for bad in ["/tmp/100%", "/tmp/$HOME", "a\"b", "a\nb", "a\\b"] {
            assert!(systemd_quote(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn launchd_plist_escapes_and_lists_every_argument() {
        let mut a = args();
        a.push("<&>".into());
        let p = launchd_plist(&a, Path::new("/Users/v/contribute"));
        assert!(p.contains("<string>--daemon</string>"));
        assert!(p.contains("<string>&lt;&amp;&gt;</string>"));
        assert!(p.contains("<string>/Users/v/contribute/daemon.log</string>"));
        assert!(p.contains("<string>org.getgovbot.contribute</string>"));
    }
}
