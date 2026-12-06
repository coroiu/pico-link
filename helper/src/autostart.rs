//! Login autostart (design 2026-12-06 sec 2.5). macOS: a per-user LaunchAgent
//! with `RunAtLoad` and `KeepAlive { SuccessfulExit = false }`, so a normal exit
//! (including "another instance is running") is not respawned but a crash is.
//! Windows (HKCU Run) and Linux (systemd user unit) are not implemented yet.
//!
//! Paths and the command runner are injected so tests never touch the real
//! `launchctl` or the real `~/Library/LaunchAgents`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::macos::Runner;

pub const DEFAULT_LABEL: &str = "com.picolink.helper";
pub const ENV_LABEL: &str = "PICO_LINK_AUTOSTART_LABEL";
const LAUNCHCTL: &str = "/bin/launchctl";
const ID: &str = "/usr/bin/id";
const TIMEOUT: Duration = Duration::from_secs(15);

/// Everything `on`/`off` need from the environment.
pub struct Env {
    pub label: String,
    /// The helper binary the agent will run (`<exe> run`).
    pub exe: PathBuf,
    pub agents_dir: PathBuf,
    pub log_dir: PathBuf,
}

impl Env {
    /// Real locations for `home`: `~/Library/LaunchAgents`, `~/Library/Logs/pico-link-helper`.
    #[must_use]
    pub fn for_home(home: &Path, exe: PathBuf, label: Option<&str>) -> Self {
        Self { label: label.unwrap_or(DEFAULT_LABEL).to_owned(), exe, agents_dir: home.join("Library/LaunchAgents"), log_dir: home.join("Library/Logs/pico-link-helper") }
    }
    #[must_use]
    pub fn plist_path(&self) -> PathBuf {
        self.agents_dir.join(format!("{}.plist", self.label))
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

#[must_use]
pub fn plist(env: &Env) -> String {
    let e = |p: &Path| xml_escape(&p.display().to_string());
    let log = env.log_dir.join("helper.log");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>run</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>10</integer>
	<key>StandardOutPath</key>
	<string>{log}</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#,
        label = xml_escape(&env.label),
        exe = e(&env.exe),
        log = e(&log)
    )
}

fn gui_domain(runner: &mut dyn Runner) -> Result<String, String> {
    let o = runner.run(ID, &["-u".to_owned()], TIMEOUT)?;
    let uid = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    if o.ok && !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()) {
        Ok(format!("gui/{uid}"))
    } else {
        Err("could not determine the user id".into())
    }
}

/// The label becomes a file name and a launchctl target: no path tricks.
pub fn check_label(label: &str) -> Result<(), String> {
    if label.is_empty() || label.contains('/') || label.contains("..") || label.contains('\\') {
        return Err(format!("invalid autostart label {label:?}: must not be empty or contain '/', '\\' or '..'"));
    }
    Ok(())
}

/// Write the plist and (re)load it. Idempotent.
pub fn enable(env: &Env, runner: &mut dyn Runner) -> Result<String, String> {
    check_label(&env.label)?;
    let domain = gui_domain(runner)?;
    std::fs::create_dir_all(&env.agents_dir).map_err(|e| format!("create {}: {e}", env.agents_dir.display()))?;
    std::fs::create_dir_all(&env.log_dir).map_err(|e| format!("create {}: {e}", env.log_dir.display()))?;
    let path = env.plist_path();
    std::fs::write(&path, plist(env)).map_err(|e| format!("write {}: {e}", path.display()))?;
    // Reload cleanly if an older copy is loaded; "not loaded" is not an error.
    let _ = runner.run(LAUNCHCTL, &["bootout".into(), format!("{domain}/{}", env.label)], TIMEOUT);
    let o = runner.run(LAUNCHCTL, &["bootstrap".into(), domain, path.display().to_string()], TIMEOUT)?;
    if !o.ok {
        return Err(format!("launchctl bootstrap failed: {}", o.stderr.trim()));
    }
    Ok(format!("autostart on: {} (logs: {})", path.display(), env.log_dir.join("helper.log").display()))
}

/// Unload and delete the plist. Idempotent.
pub fn disable(env: &Env, runner: &mut dyn Runner) -> Result<String, String> {
    check_label(&env.label)?;
    let domain = gui_domain(runner)?;
    let _ = runner.run(LAUNCHCTL, &["bootout".into(), format!("{domain}/{}", env.label)], TIMEOUT);
    let path = env.plist_path();
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(format!("autostart off: removed {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("autostart off: was not installed".into()),
        Err(e) => Err(format!("remove {}: {e}", path.display())),
    }
}

/// Entry point honouring the platform: only macOS is implemented.
pub fn run(on: bool, env: Option<&Env>, runner: &mut dyn Runner, os: &str) -> Result<String, String> {
    if os != "macos" {
        return Err(format!("autostart is not supported on {os} yet (macOS only; see the distribution design)"));
    }
    let env = env.ok_or("no HOME, cannot locate ~/Library/LaunchAgents")?;
    if on {
        enable(env, runner)
    } else {
        disable(env, runner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::Out;

    struct Fake(Vec<(String, Vec<String>)>, bool);
    impl Runner for Fake {
        fn run(&mut self, prog: &str, args: &[String], _: Duration) -> Result<Out, String> {
            self.0.push((prog.to_owned(), args.to_vec()));
            let stdout = if prog == ID { b"501\n".to_vec() } else { Vec::new() };
            let ok = !(self.1 && args.first().map(String::as_str) == Some("bootstrap"));
            Ok(Out { ok, stdout, stderr: if ok { String::new() } else { "boom".into() } })
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("plh-auto-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn plist_golden() {
        let env = Env { label: "com.example.t".into(), exe: PathBuf::from("/opt/pico link/bin/pico-link-helper"), agents_dir: PathBuf::from("/x"), log_dir: PathBuf::from("/logs/pico-link-helper") };
        let want = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>com.example.t</string>
	<key>ProgramArguments</key>
	<array>
		<string>/opt/pico link/bin/pico-link-helper</string>
		<string>run</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>10</integer>
	<key>StandardOutPath</key>
	<string>/logs/pico-link-helper/helper.log</string>
	<key>StandardErrorPath</key>
	<string>/logs/pico-link-helper/helper.log</string>
</dict>
</plist>
"#;
        assert_eq!(plist(&env), want);
    }

    #[test]
    fn plist_escapes_xml_in_paths() {
        let env = Env { label: "l".into(), exe: PathBuf::from("/a&b/<c>\"d'/h"), agents_dir: PathBuf::new(), log_dir: PathBuf::from("/l") };
        let p = plist(&env);
        assert!(p.contains("<string>/a&amp;b/&lt;c&gt;&quot;d&apos;/h</string>"));
        assert!(!p.contains("/a&b"));
    }

    #[test]
    fn enable_writes_plist_and_bootstraps_in_gui_domain() {
        let root = tmp("on");
        let env = Env::for_home(&root, PathBuf::from("/bin/h"), Some("com.test.x"));
        let mut r = Fake(vec![], false);
        enable(&env, &mut r).unwrap();
        let path = root.join("Library/LaunchAgents/com.test.x.plist");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), plist(&env));
        assert!(root.join("Library/Logs/pico-link-helper").is_dir());
        let last = r.0.last().unwrap();
        assert_eq!(last.0, LAUNCHCTL);
        assert_eq!(last.1, vec!["bootstrap".to_owned(), "gui/501".to_owned(), path.display().to_string()]);
        assert!(r.0.iter().any(|c| c.1 == ["bootout", "gui/501/com.test.x"]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enable_reports_bootstrap_failure() {
        let root = tmp("fail");
        let env = Env::for_home(&root, PathBuf::from("/bin/h"), None);
        let err = enable(&env, &mut Fake(vec![], true)).unwrap_err();
        assert!(err.contains("bootstrap failed") && err.contains("boom"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn disable_boots_out_removes_plist_and_is_idempotent() {
        let root = tmp("off");
        let env = Env::for_home(&root, PathBuf::from("/bin/h"), Some("com.test.y"));
        enable(&env, &mut Fake(vec![], false)).unwrap();
        let mut r = Fake(vec![], false);
        assert!(disable(&env, &mut r).unwrap().contains("removed"));
        assert!(!env.plist_path().exists());
        assert_eq!(r.0.last().unwrap().1, vec!["bootout".to_owned(), "gui/501/com.test.y".to_owned()]);
        assert!(disable(&env, &mut Fake(vec![], false)).unwrap().contains("not installed"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hostile_labels_are_rejected_before_touching_anything() {
        let root = tmp("label");
        let mut r = Fake(vec![], false);
        for bad in ["../evil", "a/b", "", "x..y", "a\\b"] {
            let env = Env::for_home(&root, PathBuf::from("/bin/h"), Some(bad));
            assert!(enable(&env, &mut r).unwrap_err().contains("invalid autostart label"), "{bad}");
            assert!(disable(&env, &mut r).is_err());
        }
        assert!(r.0.is_empty() && !root.exists());
    }

    #[test]
    fn other_platforms_get_a_clear_error() {
        let mut r = Fake(vec![], false);
        for os in ["windows", "linux"] {
            let e = run(true, None, &mut r, os).unwrap_err();
            assert!(e.contains("not supported") && e.contains(os));
        }
        assert!(r.0.is_empty());
    }
}
