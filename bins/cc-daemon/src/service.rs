//! User-Mode OS Service Installer (`cc-daemon service install|uninstall|status` · `S-10` / `GAS-04`).
//!
//! Strictly enforces `B-03` & `S-10` Non-Goals:
//! - Runs EXCLUSIVELY in the logged-in user context (`uid != 0` on macOS/Unix; never `LocalSystem`
//!   or `NT AUTHORITY\SYSTEM` on Windows 11) so `%USERPROFILE%` / `$HOME` CLI credentials (`claude`,
//!   `codex`, `agy`, `droid`, `gh`, SSH agent) are natively inherited without elevation or credential
//!   proxying.
//! - macOS: installs `~/Library/LaunchAgents/com.ccagent.rs.daemon.plist` (`com.ccagent.rs.daemon`)
//!   + `launchctl bootstrap gui/<uid>`, rolling back any written plist on failure.
//! - Windows 11: installs logged-in user-session host `CCAgentRsDaemon` via `schtasks.exe /Create
//!   /SC ONLOGON /RL LIMITED /IT` + `/Run`, rolling back on failure.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

/// Canonical macOS LaunchAgent label (`D2-01`, `S-10` §一 #3).
pub const MACOS_SERVICE_LABEL: &str = "com.ccagent.rs.daemon";

/// Canonical Windows 11 user-session service/host identifier (`D2-01`, `S-10` §一 #3).
pub const WINDOWS_SERVICE_NAME: &str = "CCAgentRsDaemon";

/// Target OS flavor for service installation & status reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServicePlatform {
    MacOs,
    Windows,
    Unsupported,
}

impl ServicePlatform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Unsupported
        }
    }
}

/// Captured user-session environment inspected before installing or querying the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceEnvironment {
    pub platform: ServicePlatform,
    pub home_dir: PathBuf,
    pub daemon_exe: PathBuf,
    pub uid: Option<u32>,
    pub username: String,
    pub user_domain: Option<String>,
    pub user_sid: Option<String>,
    pub path_env: String,
    pub ssh_auth_sock: Option<String>,
}

/// Parses the SID column (`S-1-...`) from `whoami.exe /user /fo csv /nh` output.
#[cfg(any(windows, test))]
pub fn parse_whoami_user_sid(csv_stdout: &str) -> Option<String> {
    for line in csv_stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Format: `"DOMAIN\User","S-1-5-21-..."` (localized header omitted by `/nh`)
        if let Some((_, rhs)) = trimmed.rsplit_once(',') {
            let sid = rhs.trim().trim_matches('"').trim();
            if sid.starts_with("S-1-") || sid.starts_with("s-1-") {
                return Some(sid.to_ascii_uppercase());
            }
        }
    }
    None
}

impl ServiceEnvironment {
    /// Reads the live OS user-session environment.
    pub fn from_system() -> Result<Self, ServiceError> {
        let platform = ServicePlatform::current();

        // On Windows, prefer `%USERPROFILE%` first so a Git Bash `$HOME` cannot mask `systemprofile`.
        let home_dir = if platform == ServicePlatform::Windows {
            std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
        } else {
            std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        }
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            ServiceError::InvalidEnvironment("unable to resolve $HOME / %USERPROFILE%".to_owned())
        })?;

        let daemon_exe = std::env::current_exe().map_err(|e| {
            ServiceError::InvalidEnvironment(format!("unable to resolve cc-daemon binary path: {e}"))
        })?;

        #[cfg(unix)]
        let uid = {
            let euid = rustix::process::geteuid().as_raw();
            let ruid = rustix::process::getuid().as_raw();
            Some(if euid == 0 || ruid == 0 { 0 } else { euid })
        };
        #[cfg(not(unix))]
        let uid = None;

        let username = if platform == ServicePlatform::Windows {
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_default()
        } else {
            std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_default()
        };

        let user_domain = std::env::var("USERDOMAIN")
            .ok()
            .filter(|s| !s.trim().is_empty());

        #[cfg(windows)]
        let user_sid = {
            use std::os::windows::process::CommandExt;
            Command::new("whoami.exe")
                .args(["/user", "/fo", "csv", "/nh"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| parse_whoami_user_sid(&String::from_utf8_lossy(&o.stdout)))
        };
        #[cfg(not(windows))]
        let user_sid = None;

        let path_env = std::env::var("PATH").unwrap_or_default();
        let ssh_auth_sock = std::env::var("SSH_AUTH_SOCK")
            .ok()
            .filter(|s| !s.trim().is_empty());

        Ok(Self {
            platform,
            home_dir,
            daemon_exe,
            uid,
            username,
            user_domain,
            user_sid,
            path_env,
            ssh_auth_sock,
        })
    }

    pub fn macos_plist_path(&self) -> PathBuf {
        self.home_dir
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{MACOS_SERVICE_LABEL}.plist"))
    }

    pub fn daemon_logs_dir(&self) -> PathBuf {
        self.home_dir.join(".cc-agent-rs").join("logs")
    }

    pub fn daemon_pids_dir(&self) -> PathBuf {
        self.home_dir.join(".cc-agent-rs").join("pids")
    }

    pub fn windows_manifest_path(&self) -> PathBuf {
        self.home_dir
            .join(".cc-agent-rs")
            .join("service")
            .join(format!("{WINDOWS_SERVICE_NAME}.json"))
    }
}

/// Structured output returned by `ServiceCommandRunner`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Injectable OS command runner seam (`launchctl` / `schtasks.exe` / `sc.exe`) for hermetic tests.
pub trait ServiceCommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String>;
}

impl<R: ServiceCommandRunner + ?Sized> ServiceCommandRunner for Arc<R> {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
        (**self).run(program, args)
    }
}

/// Production OS command runner executing real `launchctl` / `schtasks.exe` / `sc.exe`.
pub struct SystemServiceRunner;

impl ServiceCommandRunner for SystemServiceRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("failed to execute `{program}`: {e}"))?;
        Ok(CommandOutput {
            success: out.status.success(),
            exit_code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

/// Structured status returned by `cc-daemon service status` (`S-10` §二 row 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatusReport {
    pub service_id: String,
    pub platform: ServicePlatform,
    pub installed: bool,
    pub active: bool,
    pub config_path: String,
    pub user_context: String,
    pub summary: String,
}

/// Structured error returned by `ServiceManager` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    PrivilegedAccountForbidden(String),
    UnsupportedPlatform(String),
    InvalidEnvironment(String),
    IoError(String),
    CommandFailed {
        program: String,
        detail: String,
        rolled_back: bool,
    },
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PrivilegedAccountForbidden(msg) => write!(f, "{msg}"),
            Self::UnsupportedPlatform(msg) => write!(f, "{msg}"),
            Self::InvalidEnvironment(msg) => write!(f, "{msg}"),
            Self::IoError(msg) => write!(f, "service filesystem error: {msg}"),
            Self::CommandFailed {
                program,
                detail,
                rolled_back,
            } => write!(
                f,
                "service command `{program}` failed (rolled_back={rolled_back}): {detail}"
            ),
        }
    }
}

impl std::error::Error for ServiceError {}

/// Validates that the service is strictly running as a normal logged-in user, never `root`
/// (`uid == 0`) or Windows `LocalSystem` / `NT AUTHORITY\SYSTEM` (`B-03`, `S-10` §一 #3, §三).
pub fn validate_non_privileged_user_context(env: &ServiceEnvironment) -> Result<(), ServiceError> {
    if env.home_dir.as_os_str().is_empty() {
        return Err(ServiceError::InvalidEnvironment(
            "user home directory ($HOME / %USERPROFILE%) must not be empty".to_owned(),
        ));
    }

    match env.platform {
        ServicePlatform::MacOs => {
            if env.uid == Some(0) || env.username.eq_ignore_ascii_case("root") {
                return Err(ServiceError::PrivilegedAccountForbidden(
                    "拒绝以 root（uid=0）身份安装 cc-daemon 服务：必须以当前登录用户态运行以继承 $HOME 下四大 CLI 凭据与 SSH 代理（请勿使用 sudo）".to_owned(),
                ));
            }
        }
        ServicePlatform::Windows => {
            let user_upper = env.username.trim().to_ascii_uppercase();
            let domain_upper = env
                .user_domain
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            let home_lower = env.home_dir.to_string_lossy().to_ascii_lowercase();
            let sid_upper = env
                .user_sid
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();

            // Under LocalSystem, Windows sets `%USERNAME%` to `<COMPUTERNAME>$` and
            // `%USERDOMAIN%` to `NT AUTHORITY` with SID `S-1-5-18`.
            let forbidden_account = user_upper.ends_with('$')
                || domain_upper == "NT AUTHORITY"
                || matches!(
                    user_upper.as_str(),
                    "SYSTEM"
                        | "LOCALSYSTEM"
                        | "NT AUTHORITY\\SYSTEM"
                        | "LOCAL SERVICE"
                        | "NT AUTHORITY\\LOCAL SERVICE"
                        | "NETWORK SERVICE"
                        | "NT AUTHORITY\\NETWORK SERVICE"
                )
                || matches!(sid_upper.as_str(), "S-1-5-18" | "S-1-5-19" | "S-1-5-20")
                || home_lower.contains("system32\\config\\systemprofile")
                || home_lower.contains("system32/config/systemprofile");

            if forbidden_account {
                return Err(ServiceError::PrivilegedAccountForbidden(
                    "拒绝以 LocalSystem / SYSTEM 身份安装 CCAgentRsDaemon：必须以当前登录用户态运行以继承 %USERPROFILE% 下四大 CLI 凭据与 SSH 代理".to_owned(),
                ));
            }
        }
        ServicePlatform::Unsupported => {
            return Err(ServiceError::UnsupportedPlatform(
                "cc-daemon service install/uninstall currently supports macOS (launchd) and Windows 11 (CCAgentRsDaemon)".to_owned(),
            ));
        }
    }

    Ok(())
}

/// Builds the augmented user `PATH` embedded into the macOS LaunchAgent plist so `claude`,
/// `codex`, `agy`, `droid`, `git`, and `gh` remain discoverable under `launchd`.
pub fn build_augmented_macos_path(env: &ServiceEnvironment) -> String {
    let mut dirs: Vec<String> = env
        .path_env
        .split(':')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();

    let extras = [
        env.home_dir.join(".local/bin").to_string_lossy().into_owned(),
        env.home_dir.join(".cargo/bin").to_string_lossy().into_owned(),
        env.home_dir
            .join(".npm-global/bin")
            .to_string_lossy()
            .into_owned(),
        "/opt/homebrew/bin".to_owned(),
        "/usr/local/bin".to_owned(),
        "/usr/bin".to_owned(),
        "/bin".to_owned(),
        "/usr/sbin".to_owned(),
        "/sbin".to_owned(),
    ];

    for extra in extras {
        if !dirs.iter().any(|d| d == &extra) {
            dirs.push(extra);
        }
    }
    dirs.join(":")
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Renders a valid, XML-escaped macOS LaunchAgent plist for `com.ccagent.rs.daemon`.
pub fn render_macos_launchd_plist(env: &ServiceEnvironment) -> String {
    let exe = xml_escape(&env.daemon_exe.to_string_lossy());
    let home = xml_escape(&env.home_dir.to_string_lossy());
    let path_val = xml_escape(&build_augmented_macos_path(env));
    let logs = env.daemon_logs_dir();
    let stdout_log = xml_escape(&logs.join("daemon.stdout.log").to_string_lossy());
    let stderr_log = xml_escape(&logs.join("daemon.stderr.log").to_string_lossy());

    let ssh_sock_entry = match env.ssh_auth_sock.as_deref() {
        Some(sock) => format!(
            "        <key>SSH_AUTH_SOCK</key>\n        <string>{}</string>\n",
            xml_escape(sock)
        ),
        None => String::new(),
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{MACOS_SERVICE_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>run</string>
    </array>
    <key>WorkingDirectory</key>
    <string>{home}</string>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>EnvironmentVariables</key>
    <dict>
        <key>HOME</key>
        <string>{home}</string>
        <key>PATH</key>
        <string>{path_val}</string>
{ssh_sock_entry}    </dict>
    <key>StandardOutPath</key>
    <string>{stdout_log}</string>
    <key>StandardErrorPath</key>
    <string>{stderr_log}</string>
</dict>
</plist>
"#
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowsServiceManifest {
    service_name: String,
    user_context: String,
    user_profile: String,
    daemon_exe: String,
    mode: String,
}

/// Cross-platform user-mode service manager (`macOS LaunchAgent` + `Win11 CCAgentRsDaemon`).
pub struct ServiceManager<R: ServiceCommandRunner> {
    env: ServiceEnvironment,
    runner: R,
}

impl ServiceManager<SystemServiceRunner> {
    pub fn from_system() -> Result<Self, ServiceError> {
        Ok(Self::new(
            ServiceEnvironment::from_system()?,
            SystemServiceRunner,
        ))
    }
}

impl<R: ServiceCommandRunner> ServiceManager<R> {
    pub fn new(env: ServiceEnvironment, runner: R) -> Self {
        Self { env, runner }
    }

    pub fn install(&self) -> Result<ServiceStatusReport, ServiceError> {
        validate_non_privileged_user_context(&self.env)?;
        match self.env.platform {
            ServicePlatform::MacOs => self.install_macos(),
            ServicePlatform::Windows => self.install_windows(),
            ServicePlatform::Unsupported => Err(ServiceError::UnsupportedPlatform(
                "unsupported platform for cc-daemon service install".to_owned(),
            )),
        }
    }

    pub fn uninstall(&self) -> Result<ServiceStatusReport, ServiceError> {
        validate_non_privileged_user_context(&self.env)?;
        match self.env.platform {
            ServicePlatform::MacOs => self.uninstall_macos(),
            ServicePlatform::Windows => self.uninstall_windows(),
            ServicePlatform::Unsupported => Err(ServiceError::UnsupportedPlatform(
                "unsupported platform for cc-daemon service uninstall".to_owned(),
            )),
        }
    }

    pub fn status(&self) -> Result<ServiceStatusReport, ServiceError> {
        match self.env.platform {
            ServicePlatform::MacOs => self.status_macos(),
            ServicePlatform::Windows => self.status_windows(),
            ServicePlatform::Unsupported => Err(ServiceError::UnsupportedPlatform(
                "unsupported platform for cc-daemon service status".to_owned(),
            )),
        }
    }

    fn macos_domain_target(&self) -> String {
        let uid = self.env.uid.unwrap_or(501);
        format!("gui/{uid}")
    }

    fn install_macos(&self) -> Result<ServiceStatusReport, ServiceError> {
        let plist_path = self.env.macos_plist_path();
        if let Some(parent) = plist_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ServiceError::IoError(e.to_string()))?;
        }
        std::fs::create_dir_all(self.env.daemon_logs_dir())
            .map_err(|e| ServiceError::IoError(e.to_string()))?;
        std::fs::create_dir_all(self.env.daemon_pids_dir())
            .map_err(|e| ServiceError::IoError(e.to_string()))?;

        let previous_plist = std::fs::read(&plist_path).ok();
        let plist_content = render_macos_launchd_plist(&self.env);
        std::fs::write(&plist_path, &plist_content)
            .map_err(|e| ServiceError::IoError(e.to_string()))?;

        let domain = self.macos_domain_target();
        let service_target = format!("{domain}/{MACOS_SERVICE_LABEL}");

        // Best-effort bootout of any prior loaded agent before bootstrapping the updated plist
        let _ = self
            .runner
            .run("launchctl", &["bootout".to_owned(), service_target.clone()]);

        let boot_res = self.runner.run(
            "launchctl",
            &[
                "bootstrap".to_owned(),
                domain,
                plist_path.to_string_lossy().into_owned(),
            ],
        );

        let bootstrap_err = match boot_res {
            Ok(out) if out.success => None,
            Ok(out) => Some(format!(
                "exit={} stderr={}",
                out.exit_code,
                out.stderr.trim()
            )),
            Err(err) => Some(err),
        };

        if let Some(detail) = bootstrap_err {
            // Rollback written plist on failure (`S-10` §三 row 4)
            rollback_file(&plist_path, previous_plist.as_deref());
            return Err(ServiceError::CommandFailed {
                program: "launchctl bootstrap".to_owned(),
                detail,
                rolled_back: true,
            });
        }

        // Best-effort kickstart so the LaunchAgent transitions to running immediately
        let _ = self.runner.run(
            "launchctl",
            &["kickstart".to_owned(), "-k".to_owned(), service_target],
        );

        Ok(ServiceStatusReport {
            service_id: MACOS_SERVICE_LABEL.to_owned(),
            platform: ServicePlatform::MacOs,
            installed: true,
            active: true,
            config_path: plist_path.to_string_lossy().into_owned(),
            user_context: self.env.username.clone(),
            summary: format!("服务运行中（{MACOS_SERVICE_LABEL} / {WINDOWS_SERVICE_NAME}）"),
        })
    }

    fn uninstall_macos(&self) -> Result<ServiceStatusReport, ServiceError> {
        let plist_path = self.env.macos_plist_path();
        let service_target = format!("{}/{MACOS_SERVICE_LABEL}", self.macos_domain_target());

        let _ = self
            .runner
            .run("launchctl", &["bootout".to_owned(), service_target]);

        if plist_path.exists() {
            std::fs::remove_file(&plist_path)
                .map_err(|e| ServiceError::IoError(e.to_string()))?;
        }

        Ok(ServiceStatusReport {
            service_id: MACOS_SERVICE_LABEL.to_owned(),
            platform: ServicePlatform::MacOs,
            installed: false,
            active: false,
            config_path: plist_path.to_string_lossy().into_owned(),
            user_context: self.env.username.clone(),
            summary: format!("服务已卸载（{MACOS_SERVICE_LABEL}）"),
        })
    }

    fn status_macos(&self) -> Result<ServiceStatusReport, ServiceError> {
        let plist_path = self.env.macos_plist_path();
        let installed = plist_path.exists();
        let active = self
            .runner
            .run(
                "launchctl",
                &["list".to_owned(), MACOS_SERVICE_LABEL.to_owned()],
            )
            .map(|out| out.success)
            .unwrap_or(false);

        let summary = if active {
            format!("服务运行中（{MACOS_SERVICE_LABEL} / {WINDOWS_SERVICE_NAME}）")
        } else if installed {
            format!("服务已安装但未运行（{MACOS_SERVICE_LABEL}）")
        } else {
            format!("服务未安装（{MACOS_SERVICE_LABEL}）")
        };

        Ok(ServiceStatusReport {
            service_id: MACOS_SERVICE_LABEL.to_owned(),
            platform: ServicePlatform::MacOs,
            installed,
            active,
            config_path: plist_path.to_string_lossy().into_owned(),
            user_context: self.env.username.clone(),
            summary,
        })
    }

    fn install_windows(&self) -> Result<ServiceStatusReport, ServiceError> {
        let manifest_path = self.env.windows_manifest_path();
        if let Some(parent) = manifest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ServiceError::IoError(e.to_string()))?;
        }
        std::fs::create_dir_all(self.env.daemon_logs_dir())
            .map_err(|e| ServiceError::IoError(e.to_string()))?;
        std::fs::create_dir_all(self.env.daemon_pids_dir())
            .map_err(|e| ServiceError::IoError(e.to_string()))?;

        let previous_manifest = std::fs::read(&manifest_path).ok();
        let manifest = WindowsServiceManifest {
            service_name: WINDOWS_SERVICE_NAME.to_owned(),
            user_context: self.env.username.clone(),
            user_profile: self.env.home_dir.to_string_lossy().into_owned(),
            daemon_exe: self.env.daemon_exe.to_string_lossy().into_owned(),
            mode: "user_session_logon_host".to_owned(),
        };
        let manifest_json = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| ServiceError::IoError(e.to_string()))?;
        std::fs::write(&manifest_path, &manifest_json)
            .map_err(|e| ServiceError::IoError(e.to_string()))?;

        // Logged-in user-session logon task (`/RL LIMITED /IT`): inherits 100% of %USERPROFILE%
        // credentials & SSH agent without requiring LocalSystem or storing user passwords (`B-03`).
        let task_cmd = format!("\"{}\" run", self.env.daemon_exe.to_string_lossy());
        let create_args = vec![
            "/Create".to_owned(),
            "/TN".to_owned(),
            WINDOWS_SERVICE_NAME.to_owned(),
            "/TR".to_owned(),
            task_cmd,
            "/SC".to_owned(),
            "ONLOGON".to_owned(),
            "/RL".to_owned(),
            "LIMITED".to_owned(),
            "/IT".to_owned(),
            "/F".to_owned(),
        ];

        let create_err = match self.runner.run("schtasks.exe", &create_args) {
            Ok(out) if out.success => None,
            Ok(out) => Some(format!(
                "exit={} stderr={}",
                out.exit_code,
                out.stderr.trim()
            )),
            Err(err) => Some(err),
        };
        if let Some(detail) = create_err {
            rollback_file(&manifest_path, previous_manifest.as_deref());
            return Err(ServiceError::CommandFailed {
                program: "schtasks.exe /Create".to_owned(),
                detail,
                rolled_back: true,
            });
        }

        let run_res = self.runner.run(
            "schtasks.exe",
            &[
                "/Run".to_owned(),
                "/TN".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
            ],
        );
        let run_err = match run_res {
            Ok(out) if out.success => None,
            Ok(out) => Some(format!(
                "exit={} stderr={}",
                out.exit_code,
                out.stderr.trim()
            )),
            Err(err) => Some(err),
        };
        if let Some(detail) = run_err {
            // Rollback both scheduled task registration and manifest file on startup failure
            let _ = self.runner.run(
                "schtasks.exe",
                &[
                    "/Delete".to_owned(),
                    "/TN".to_owned(),
                    WINDOWS_SERVICE_NAME.to_owned(),
                    "/F".to_owned(),
                ],
            );
            rollback_file(&manifest_path, previous_manifest.as_deref());
            return Err(ServiceError::CommandFailed {
                program: "schtasks.exe /Run".to_owned(),
                detail,
                rolled_back: true,
            });
        }

        Ok(ServiceStatusReport {
            service_id: WINDOWS_SERVICE_NAME.to_owned(),
            platform: ServicePlatform::Windows,
            installed: true,
            active: true,
            config_path: manifest_path.to_string_lossy().into_owned(),
            user_context: self.env.username.clone(),
            summary: format!("服务运行中（{MACOS_SERVICE_LABEL} / {WINDOWS_SERVICE_NAME}）"),
        })
    }

    fn uninstall_windows(&self) -> Result<ServiceStatusReport, ServiceError> {
        let manifest_path = self.env.windows_manifest_path();
        let _ = self.runner.run(
            "schtasks.exe",
            &[
                "/End".to_owned(),
                "/TN".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
            ],
        );
        let _ = self.runner.run(
            "schtasks.exe",
            &[
                "/Delete".to_owned(),
                "/TN".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
                "/F".to_owned(),
            ],
        );
        if manifest_path.exists() {
            std::fs::remove_file(&manifest_path)
                .map_err(|e| ServiceError::IoError(e.to_string()))?;
        }

        Ok(ServiceStatusReport {
            service_id: WINDOWS_SERVICE_NAME.to_owned(),
            platform: ServicePlatform::Windows,
            installed: false,
            active: false,
            config_path: manifest_path.to_string_lossy().into_owned(),
            user_context: self.env.username.clone(),
            summary: format!("服务已卸载（{WINDOWS_SERVICE_NAME}）"),
        })
    }

    fn status_windows(&self) -> Result<ServiceStatusReport, ServiceError> {
        let manifest_path = self.env.windows_manifest_path();
        let scm_out = self
            .runner
            .run("sc.exe", &["query".to_owned(), WINDOWS_SERVICE_NAME.to_owned()])
            .ok();
        let scm_active = scm_out
            .as_ref()
            .is_some_and(|o| o.success && o.stdout.contains("RUNNING"));

        // Locale-invariant .NET enum check (`Running`) works across all Windows 11 UI languages.
        let pwsh_out = self
            .runner
            .run(
                "powershell.exe",
                &[
                    "-NoProfile".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-Command".to_owned(),
                    format!(
                        "(Get-ScheduledTask -TaskName '{WINDOWS_SERVICE_NAME}' -ErrorAction SilentlyContinue).State"
                    ),
                ],
            )
            .ok();
        let pwsh_state = pwsh_out
            .as_ref()
            .filter(|o| o.success)
            .map(|o| o.stdout.trim().to_owned())
            .filter(|s| !s.is_empty());
        let pwsh_running = pwsh_state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("Running"));

        let task_out = self
            .runner
            .run(
                "schtasks.exe",
                &[
                    "/Query".to_owned(),
                    "/TN".to_owned(),
                    WINDOWS_SERVICE_NAME.to_owned(),
                    "/FO".to_owned(),
                    "CSV".to_owned(),
                    "/NH".to_owned(),
                ],
            )
            .ok();
        let task_exists = task_out.as_ref().is_some_and(|o| o.success) || pwsh_state.is_some();
        let task_running = pwsh_running
            || task_out.as_ref().is_some_and(|o| {
                if !o.success {
                    return false;
                }
                let lower = o.stdout.to_ascii_lowercase();
                lower.contains("running")
                    || o.stdout.contains("正在运行")
                    || o.stdout.contains("実行中")
                    || lower.contains("wird ausgeführt")
                    || lower.contains("en cours")
            });

        let installed = manifest_path.exists() || task_exists || scm_active;
        let active = scm_active || task_running;
        let summary = if active {
            format!("服务运行中（{MACOS_SERVICE_LABEL} / {WINDOWS_SERVICE_NAME}）")
        } else if installed {
            format!("服务已安装但未运行（{WINDOWS_SERVICE_NAME}）")
        } else {
            format!("服务未安装（{WINDOWS_SERVICE_NAME}）")
        };

        Ok(ServiceStatusReport {
            service_id: WINDOWS_SERVICE_NAME.to_owned(),
            platform: ServicePlatform::Windows,
            installed,
            active,
            config_path: manifest_path.to_string_lossy().into_owned(),
            user_context: self.env.username.clone(),
            summary,
        })
    }
}

fn rollback_file(path: &Path, previous: Option<&[u8]>) {
    match previous {
        Some(bytes) => {
            let _ = std::fs::write(path, bytes);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct FakeServiceRunner {
        responses: Mutex<VecDeque<Result<CommandOutput, String>>>,
        calls: Mutex<Vec<(String, Vec<String>)>>,
    }

    impl FakeServiceRunner {
        fn with_responses(list: Vec<Result<CommandOutput, String>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(list)),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<(String, Vec<String>)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl ServiceCommandRunner for FakeServiceRunner {
        fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
            self.calls
                .lock()
                .unwrap()
                .push((program.to_owned(), args.to_vec()));
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| {
                    Ok(CommandOutput {
                        success: true,
                        exit_code: 0,
                        stdout: String::new(),
                        stderr: String::new(),
                    })
                })
        }
    }

    fn ok_out(stdout: &str) -> Result<CommandOutput, String> {
        Ok(CommandOutput {
            success: true,
            exit_code: 0,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        })
    }

    fn fail_out(code: i32, stderr: &str) -> Result<CommandOutput, String> {
        Ok(CommandOutput {
            success: false,
            exit_code: code,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        })
    }

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cc_daemon_svc_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp home");
        dir
    }

    #[test]
    fn rejects_root_on_macos_and_local_system_on_windows() {
        let mac_root = ServiceEnvironment {
            platform: ServicePlatform::MacOs,
            home_dir: PathBuf::from("/var/root"),
            daemon_exe: PathBuf::from("/usr/local/bin/cc-daemon"),
            uid: Some(0),
            username: "root".to_owned(),
            user_domain: None,
            user_sid: None,
            path_env: "/usr/bin:/bin".to_owned(),
            ssh_auth_sock: None,
        };
        assert!(matches!(
            validate_non_privileged_user_context(&mac_root),
            Err(ServiceError::PrivilegedAccountForbidden(_))
        ));

        for (user, domain, sid, profile) in [
            ("SYSTEM", Some("NT AUTHORITY"), Some("S-1-5-18"), r"C:\Windows\System32\config\systemprofile"),
            ("NT AUTHORITY\\SYSTEM", None, None, r"C:\Users\dev"),
            ("LocalSystem", None, None, r"C:\Users\dev"),
            ("dev", None, Some("S-1-5-18"), r"C:\Users\dev"),
            // Real Windows LocalSystem machine account (`<HOST>$`) even when `$HOME` is set
            ("WORKSTATION-01$", None, None, r"C:\Users\dev"),
            ("svc", Some("NT AUTHORITY"), None, r"C:\Users\dev"),
        ] {
            let win_sys = ServiceEnvironment {
                platform: ServicePlatform::Windows,
                home_dir: PathBuf::from(profile),
                daemon_exe: PathBuf::from(r"C:\Tools\cc-daemon.exe"),
                uid: None,
                username: user.to_owned(),
                user_domain: domain.map(str::to_owned),
                user_sid: sid.map(str::to_owned),
                path_env: String::new(),
                ssh_auth_sock: None,
            };
            assert!(
                matches!(
                    validate_non_privileged_user_context(&win_sys),
                    Err(ServiceError::PrivilegedAccountForbidden(_))
                ),
                "expected LocalSystem rejection for user={user} domain={domain:?} sid={sid:?}"
            );
        }

        // Verify `whoami.exe /user /fo csv /nh` SID parser
        assert_eq!(
            parse_whoami_user_sid("\"nt authority\\system\",\"S-1-5-18\"\r\n"),
            Some("S-1-5-18".to_owned())
        );
        assert_eq!(
            parse_whoami_user_sid("\"WORKSTATION\\gordon\",\"S-1-5-21-12345-67890-1001\"\n"),
            Some("S-1-5-21-12345-67890-1001".to_owned())
        );
    }

    #[test]
    fn macos_plist_generation_escapes_xml_and_inherits_user_path_and_ssh() {
        let home = temp_home("plist");
        let env = ServiceEnvironment {
            platform: ServicePlatform::MacOs,
            home_dir: home.clone(),
            daemon_exe: PathBuf::from("/Applications/CC & Agent/cc-daemon"),
            uid: Some(501),
            username: "gordon".to_owned(),
            user_domain: None,
            user_sid: None,
            path_env: "/opt/custom/bin:/usr/bin".to_owned(),
            ssh_auth_sock: Some("/tmp/com.apple.launchd.ssh/Listeners".to_owned()),
        };

        let plist = render_macos_launchd_plist(&env);
        assert!(plist.contains("<string>com.ccagent.rs.daemon</string>"));
        assert!(plist.contains("<string>/Applications/CC &amp; Agent/cc-daemon</string>"));
        assert!(plist.contains("<string>run</string>"));
        assert!(plist.contains("<key>KeepAlive</key>\n    <true/>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(plist.contains("<key>SSH_AUTH_SOCK</key>"));
        assert!(plist.contains("/opt/homebrew/bin"));
        assert!(plist.contains(".cargo/bin"));

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn macos_install_rollback_on_bootstrap_failure_and_clean_uninstall() {
        let home = temp_home("mac_rb");
        let env = ServiceEnvironment {
            platform: ServicePlatform::MacOs,
            home_dir: home.clone(),
            daemon_exe: PathBuf::from("/Users/gordon/.cargo/bin/cc-daemon"),
            uid: Some(501),
            username: "gordon".to_owned(),
            user_domain: None,
            user_sid: None,
            path_env: "/usr/bin:/bin".to_owned(),
            ssh_auth_sock: None,
        };
        let plist_path = env.macos_plist_path();

        // 1. Failing `launchctl bootstrap` MUST roll back newly written plist file
        let failing_runner = Arc::new(FakeServiceRunner::with_responses(vec![
            ok_out(""),                         // bootout prior
            fail_out(5, "Bootstrap failed: 5"), // bootstrap fails
        ]));
        let mgr_fail = ServiceManager::new(env.clone(), Arc::clone(&failing_runner));
        let err = mgr_fail.install().unwrap_err();
        assert!(matches!(
            err,
            ServiceError::CommandFailed {
                rolled_back: true,
                ..
            }
        ));
        assert!(
            !plist_path.exists(),
            "plist must be rolled back when launchctl bootstrap fails"
        );

        // 2. Successful install -> status active -> uninstall removes plist cleanly
        let ok_runner = Arc::new(FakeServiceRunner::with_responses(vec![
            ok_out(""), // bootout prior
            ok_out(""), // bootstrap
            ok_out(""), // kickstart
            ok_out("{\"Label\" = \"com.ccagent.rs.daemon\";}"), // status launchctl list
            ok_out(""), // uninstall bootout
        ]));
        let mgr = ServiceManager::new(env, Arc::clone(&ok_runner));
        let installed = mgr.install().expect("install macos service");
        assert!(installed.installed && installed.active);
        assert!(plist_path.exists());

        let status = mgr.status().expect("status macos service");
        assert!(status.installed && status.active);
        assert!(status.summary.contains("com.ccagent.rs.daemon"));

        let removed = mgr.uninstall().expect("uninstall macos service");
        assert!(!removed.installed && !removed.active);
        assert!(!plist_path.exists());

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn windows_user_session_service_install_rollback_and_localized_status() {
        let home = temp_home("win_svc");
        let env = ServiceEnvironment {
            platform: ServicePlatform::Windows,
            home_dir: home.clone(),
            daemon_exe: PathBuf::from(r"C:\Users\gordon\.cargo\bin\cc-daemon.exe"),
            uid: None,
            username: "gordon".to_owned(),
            user_domain: Some("WORKSTATION".to_owned()),
            user_sid: Some("S-1-5-21-1001".to_owned()),
            path_env: String::new(),
            ssh_auth_sock: None,
        };
        let manifest_path = env.windows_manifest_path();

        // 1. Failing `/Run` after `/Create` MUST delete scheduled task AND remove manifest file
        let failing_runner = Arc::new(FakeServiceRunner::with_responses(vec![
            ok_out("SUCCESS: task created"),
            fail_out(1, "ERROR: Access is denied"),
            ok_out("SUCCESS: task deleted"),
        ]));
        let mgr_fail = ServiceManager::new(env.clone(), Arc::clone(&failing_runner));
        let err = mgr_fail.install().unwrap_err();
        assert!(matches!(
            err,
            ServiceError::CommandFailed {
                rolled_back: true,
                ..
            }
        ));
        assert!(!manifest_path.exists());
        // Observe calls purely via external fake handle (CS-08: zero private-field coupling)
        assert!(
            failing_runner
                .calls()
                .iter()
                .any(|(prog, args)| prog == "schtasks.exe" && args.iter().any(|a| a == "/Delete")),
            "failed /Run must trigger schtasks.exe /Delete rollback"
        );

        // 2. Successful install + zh-CN localized schtasks (`正在运行`) + invariant PowerShell `Running`
        let ok_runner = Arc::new(FakeServiceRunner::with_responses(vec![
            ok_out("SUCCESS: task created"),
            ok_out("SUCCESS: task started"),
            // Status check #1: sc.exe inactive, PowerShell returns locale-invariant `Running`, schtasks localized zh-CN
            fail_out(1060, "sc.exe service not installed"),
            ok_out("Running\r\n"),
            ok_out("\"\\CCAgentRsDaemon\",\"N/A\",\"正在运行\""),
            // Status check #2: PowerShell unavailable, localized zh-CN schtasks `正在运行` still detects active
            fail_out(1060, "sc.exe service not installed"),
            fail_out(1, "powershell unavailable"),
            ok_out("\"\\CCAgentRsDaemon\",\"N/A\",\"正在运行\""),
            ok_out("SUCCESS: ended"),
            ok_out("SUCCESS: deleted"),
        ]));
        let mgr = ServiceManager::new(env, Arc::clone(&ok_runner));
        let installed = mgr.install().expect("install win11 user host");
        assert!(installed.installed && installed.active);
        assert!(manifest_path.exists());

        let status_pwsh = mgr.status().expect("status via powershell enum");
        assert!(status_pwsh.installed && status_pwsh.active);
        assert!(status_pwsh.summary.contains("CCAgentRsDaemon"));

        let status_zh = mgr.status().expect("status via zh-CN schtasks fallback");
        assert!(status_zh.installed && status_zh.active);

        let removed = mgr.uninstall().expect("uninstall win11 user host");
        assert!(!removed.installed && !removed.active);
        assert!(!manifest_path.exists());

        let _ = std::fs::remove_dir_all(&home);
    }
}
