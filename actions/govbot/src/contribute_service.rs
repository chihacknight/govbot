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
        /// The govbot the service runs (default: this one). It must stay put and be writable only
        /// by you or root, e.g. /usr/local/bin/govbot or /opt/homebrew/bin/govbot
        #[arg(long)]
        exe: Option<PathBuf>,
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

/// The program the service will run on every boot, as the volunteer, with their worker key and
/// Docker access: refuse one that may vanish or be swapped. Not under a temp folder (cleanup
/// removes it and another user can put a file there), not a versioned Homebrew Cellar path (gone
/// after an upgrade), and on Unix the file and every folder above it owned by you or root and not
/// writable by group or others.
pub fn check_service_exe(exe: &Path) -> Result<PathBuf> {
    let hint = "pass --exe with a lasting path, such as /usr/local/bin/govbot";
    if exe.components().any(|c| c.as_os_str() == "Cellar") {
        bail!("{} is a versioned Homebrew path that goes away on upgrade; {hint} (e.g. /opt/homebrew/bin/govbot)", exe.display());
    }
    let real = fs::canonicalize(exe).with_context(|| format!("{} does not exist", exe.display()))?;
    let temps: Vec<PathBuf> = [std::env::temp_dir(), "/tmp".into(), "/var/tmp".into(), "/private/tmp".into(), "/private/var/folders".into()]
        .into_iter()
        .map(|t| fs::canonicalize(&t).unwrap_or(t))
        .collect();
    for p in [exe, real.as_path()] {
        if temps.iter().any(|t| p.starts_with(t)) {
            bail!("{} is in a temp folder, which a service can't safely run from; {hint}", p.display());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let me = fs::metadata(user_home()?).map(|m| m.uid()).unwrap_or(u32::MAX);
        for p in real.ancestors().chain(exe.ancestors()).filter(|p| !p.as_os_str().is_empty()) {
            let m = fs::metadata(p)?;
            if m.uid() != 0 && m.uid() != me {
                bail!("{} is owned by another user, who could replace {}; {hint}", p.display(), real.display());
            }
            let group_ok = m.mode() & 0o020 == 0 || own_private_group(m.gid());
            if m.mode() & 0o002 != 0 || !group_ok {
                bail!("{} can be written by group or others, who could replace {}; {hint}", p.display(), real.display());
            }
        }
    }
    // Keep the path as given when it is a lasting link (e.g. /opt/homebrew/bin/govbot), so an
    // upgrade that moves the link's target is followed.
    Ok(if exe.is_absolute() { exe.to_path_buf() } else { real })
}

/// Is `gid` the volunteer's own group (Debian and Ubuntu give each user one, named after them, and a
/// umask of 002, so group-writable files there are still only theirs)? Read from /etc/group: the
/// name must be the user's and no one else may be listed in it.
#[cfg(unix)]
fn own_private_group(gid: u32) -> bool {
    let Ok(user) = std::env::var("USER") else { return false };
    let Ok(text) = fs::read_to_string("/etc/group") else { return false };
    text.lines().any(|l| {
        let f: Vec<&str> = l.split(':').collect();
        f.len() == 4 && f[0] == user && f[2] == gid.to_string() && f[3].split(',').all(|m| m.is_empty() || m == user)
    })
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
        ServiceCommand::Install { home, work, keyring, intake, every_hours, poll_minutes, exe, print } => {
            let home = absolute(&home).context("run `govbot contribute init` first")?;
            crate::contribute::worker_key(&home)?;
            let args = daemon_args(
                &check_service_exe(&exe.map(Ok).unwrap_or_else(std::env::current_exe)?)?, &home, &absolute_or_url(&work)?, &absolute(&keyring)?,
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
                // restart, not `enable --now`: a running unit must pick up the new settings.
                sh("systemctl", &["--user", "enable", UNIT_NAME])?;
                sh("systemctl", &["--user", "restart", UNIT_NAME])?;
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
        let log = Path::new("/Users/v/contribute").join("daemon.log"); // `\daemon.log` when the tests run on Windows
        assert!(p.contains(&format!("<string>{}</string>", log.display())));
        assert!(p.contains("<string>org.getgovbot.contribute</string>"));
    }

    #[cfg(unix)]
    #[test]
    fn service_exe_must_be_lasting_and_only_ours() {
        use std::os::unix::fs::PermissionsExt;
        // A temp folder: refused.
        let t = tempfile::tempdir().unwrap();
        let exe = t.path().join("govbot");
        fs::write(&exe, "").unwrap();
        assert!(check_service_exe(&exe).unwrap_err().to_string().contains("temp folder"));
        // A Homebrew Cellar path: refused.
        assert!(check_service_exe(Path::new("/opt/homebrew/Cellar/govbot/1.0/bin/govbot")).unwrap_err().to_string().contains("Homebrew"));
        // Under the volunteer's own folder: fine, unless a folder above it is group-writable.
        let base = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        fs::set_permissions(base.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let exe = base.path().join("govbot");
        fs::write(&exe, "").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let ok = check_service_exe(&exe);
        if ok.is_ok() {
            fs::set_permissions(base.path(), fs::Permissions::from_mode(0o757)).unwrap();
            assert!(check_service_exe(&exe).unwrap_err().to_string().contains("group or others"));
            fs::set_permissions(base.path(), fs::Permissions::from_mode(0o755)).unwrap();
        } else {
            // This checkout itself sits under a folder others can write (a CI runner): still refused.
            assert!(ok.unwrap_err().to_string().contains("--exe"));
        }
    }
}
