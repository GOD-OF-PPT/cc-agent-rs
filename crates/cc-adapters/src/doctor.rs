//! Host environment doctor (`S-07` / `UC-02` / `B-03`).
//!
//! Concurrently probes local CLI installations (`claude`, `codex`, `agy`, `droid`, `git`, `gh`)
//! and daemon service readiness with per-tool (`3 s`) and overall (`10 s`) timeout budgets.
//! Strictly adheres to `B-03`: never downloads/installs binaries and never reads or exposes
//! subscription secrets or API keys.

use crate::harness::ChannelProfileConfig;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, EffortLevel, ErrorCode, HarnessChannelDescriptor, HarnessKind,
    HarnessModelDescriptor, HostDoctorReport, HostToolAuthState, HostToolKind, HostToolProbeItem,
};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

/// Default per-tool probe timeout (`S-07` §4.2).
pub const DEFAULT_PER_TOOL_TIMEOUT: Duration = Duration::from_secs(3);

/// Default overall Host Doctor budget (`S-07` §五 `HOST_DOCTOR_TIMEOUT`).
pub const DEFAULT_OVERALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Canonical ordering of all 6 dependencies reported by Host Doctor (`S-07` metadata).
pub const DOCTOR_TOOL_ORDER: [HostToolKind; 6] = [
    HostToolKind::Claude,
    HostToolKind::Codex,
    HostToolKind::Agy,
    HostToolKind::Droid,
    HostToolKind::Git,
    HostToolKind::Gh,
];

/// Configuration for `HostDoctorProber`, allowing hermetic isolated testing with fake `PATH`s.
#[derive(Clone)]
pub struct DoctorProbeConfig {
    pub search_paths: Vec<PathBuf>,
    pub home_dir: Option<PathBuf>,
    pub per_tool_timeout: Duration,
    pub overall_timeout: Duration,
    pub service_probe: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Optional explicit multi-subscription `Channel` profile declarations (`S-19` / `UC-09`).
    pub channels: Vec<ChannelProfileConfig>,
}

impl std::fmt::Debug for DoctorProbeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DoctorProbeConfig")
            .field("search_paths", &self.search_paths)
            .field("home_dir", &self.home_dir)
            .field("per_tool_timeout", &self.per_tool_timeout)
            .field("overall_timeout", &self.overall_timeout)
            .field("has_custom_service_probe", &self.service_probe.is_some())
            .field("channels_len", &self.channels.len())
            .finish()
    }
}

impl DoctorProbeConfig {
    /// Builds production probe settings from OS `PATH`, standard user CLI bins, and `$HOME`.
    pub fn system_default() -> Self {
        #[cfg(windows)]
        let home_dir = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        #[cfg(not(windows))]
        let home_dir = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let mut search_paths: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|raw| std::env::split_paths(&raw).collect())
            .unwrap_or_default();

        if let Some(ref home) = home_dir {
            for rel in [".local/bin", ".cargo/bin", ".npm-global/bin"] {
                let candidate = home.join(rel);
                if !search_paths.contains(&candidate) {
                    search_paths.push(candidate);
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            for sys in ["/opt/homebrew/bin", "/usr/local/bin"] {
                let candidate = PathBuf::from(sys);
                if !search_paths.contains(&candidate) {
                    search_paths.push(candidate);
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            let mut win_candidates: Vec<PathBuf> = Vec::new();
            if let Some(appdata) = std::env::var_os("APPDATA") {
                win_candidates.push(PathBuf::from(appdata).join("npm"));
            }
            if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
                let base = PathBuf::from(local_appdata);
                win_candidates.push(base.join("pnpm"));
                win_candidates.push(
                    base.join("Programs")
                        .join("Microsoft VS Code")
                        .join("bin"),
                );
                win_candidates.push(
                    base.join("Programs")
                        .join("cursor")
                        .join("resources")
                        .join("app")
                        .join("bin"),
                );
            }
            if let Some(ref home) = home_dir {
                win_candidates.push(home.join(".bun").join("bin"));
            }
            for sys in [
                r"C:\Program Files\Git\cmd",
                r"C:\Program Files\GitHub CLI",
                r"C:\Program Files\nodejs",
            ] {
                win_candidates.push(PathBuf::from(sys));
            }
            for candidate in win_candidates {
                if !search_paths.contains(&candidate) {
                    search_paths.push(candidate);
                }
            }
        }

        Self {
            search_paths,
            home_dir,
            per_tool_timeout: DEFAULT_PER_TOOL_TIMEOUT,
            overall_timeout: DEFAULT_OVERALL_TIMEOUT,
            service_probe: None,
            channels: Vec::new(),
        }
    }

    /// Builds a hermetic configuration restricted exclusively to the provided directories.
    pub fn isolated(search_paths: Vec<PathBuf>, home_dir: PathBuf) -> Self {
        Self {
            search_paths,
            home_dir: Some(home_dir),
            per_tool_timeout: DEFAULT_PER_TOOL_TIMEOUT,
            overall_timeout: DEFAULT_OVERALL_TIMEOUT,
            service_probe: None,
            channels: Vec::new(),
        }
    }

    pub fn with_per_tool_timeout(mut self, timeout: Duration) -> Self {
        self.per_tool_timeout = timeout;
        self
    }

    pub fn with_overall_timeout(mut self, timeout: Duration) -> Self {
        self.overall_timeout = timeout;
        self
    }

    pub fn with_service_probe<F>(mut self, probe: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.service_probe = Some(Arc::new(probe));
        self
    }

    /// Declares explicit host subscription channels surfaced in `HostDoctorReport.channels` (`S-19`).
    pub fn with_channels(mut self, channels: Vec<ChannelProfileConfig>) -> Self {
        self.channels = channels;
        self
    }
}

/// Concurrent local CLI & daemon service prober (`S-07` / `UC-02`).
#[derive(Clone)]
pub struct HostDoctorProber {
    config: DoctorProbeConfig,
    redactor: Arc<SecretRedactor>,
}

impl HostDoctorProber {
    pub fn new(config: DoctorProbeConfig) -> Self {
        Self {
            config,
            redactor: Arc::new(SecretRedactor::new()),
        }
    }

    pub fn system_default() -> Self {
        Self::new(DoctorProbeConfig::system_default())
    }

    /// Probes all 6 dependencies concurrently within `overall_timeout` (`10 s` default).
    pub async fn probe_report(
        &self,
        host_id: &str,
        checked_at_ms: i64,
    ) -> Result<HostDoctorReport, AppError> {
        let host_id_owned = host_id.to_owned();
        let fut = async {
            let (claude, codex, agy, droid, git, gh, service_active) = tokio::join!(
                self.probe_single_tool(HostToolKind::Claude),
                self.probe_single_tool(HostToolKind::Codex),
                self.probe_single_tool(HostToolKind::Agy),
                self.probe_single_tool(HostToolKind::Droid),
                self.probe_single_tool(HostToolKind::Git),
                self.probe_single_tool(HostToolKind::Gh),
                self.probe_service_active(),
            );
            let items = vec![claude, codex, agy, droid, git, gh];
            let discovered_models = self.collect_discovered_models(&items).await;
            let channels = self.collect_discovered_channels(&items).await;
            let tools_json = serde_json::to_string(&items).map_err(|_| {
                AppError::from_code(ErrorCode::InternalError, Some(host_id_owned.clone()), None)
            })?;
            Ok::<HostDoctorReport, AppError>(HostDoctorReport {
                host_id: host_id_owned.clone(),
                service_active,
                tools_json,
                checked_at_ms,
                discovered_models,
                channels,
            })
        };

        match tokio::time::timeout(self.config.overall_timeout, fut).await {
            Ok(res) => res,
            Err(_) => Err(AppError::from_code(
                ErrorCode::HostDoctorTimeout,
                Some(host_id.to_owned()),
                None,
            )),
        }
    }

    /// Probes all 6 dependencies and returns typed items directly (useful for CLI & tests).
    pub async fn probe_items(&self) -> Result<(Vec<HostToolProbeItem>, bool), AppError> {
        let report = self.probe_report("local-host", 0).await?;
        let items: Vec<HostToolProbeItem> = serde_json::from_str(&report.tools_json)
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;
        Ok((items, report.service_active))
    }

    async fn collect_discovered_models(
        &self,
        items: &[HostToolProbeItem],
    ) -> Vec<HarnessModelDescriptor> {
        let mut models = Vec::new();
        if let Some(claude) = items.iter().find(|i| i.tool == HostToolKind::Claude)
            && claude.installed
        {
            models.push(HarnessModelDescriptor {
                harness: HarnessKind::Claude,
                canonical_id: "claude-sonnet-4-6".to_owned(),
                display_name: "Claude Sonnet 4.6".to_owned(),
                aliases: vec!["sonnet".to_owned(), "claude-sonnet".to_owned()],
                supported_efforts: vec![
                    EffortLevel::Low,
                    EffortLevel::Medium,
                    EffortLevel::High,
                    EffortLevel::Max,
                ],
                supports_images: true,
            });
            models.push(HarnessModelDescriptor {
                harness: HarnessKind::Claude,
                canonical_id: "claude-opus-4-6".to_owned(),
                display_name: "Claude Opus 4.6".to_owned(),
                aliases: vec!["opus".to_owned(), "claude-opus".to_owned()],
                supported_efforts: vec![
                    EffortLevel::Low,
                    EffortLevel::Medium,
                    EffortLevel::High,
                    EffortLevel::Max,
                ],
                supports_images: true,
            });
        }
        if let Some(agy) = items.iter().find(|i| i.tool == HostToolKind::Agy)
            && agy.installed
        {
            let mut agy_models = if agy.auth_state == HostToolAuthState::Ready {
                if let Some(bin) = resolve_binary_in_paths("agy", &self.config.search_paths) {
                    let probe_budget = self
                        .config
                        .per_tool_timeout
                        .min(Duration::from_millis(1800));
                    crate::agy_acp::probe_agy_models_fast(
                        &bin,
                        self.config.home_dir.as_deref(),
                        probe_budget,
                        &self.redactor,
                    )
                    .await
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if agy_models.is_empty() {
                agy_models = crate::agy_acp::default_agy_fallback_models();
            }
            models.extend(agy_models);
        }
        if let Some(codex) = items.iter().find(|i| i.tool == HostToolKind::Codex)
            && codex.installed
        {
            let mut codex_models = if codex.auth_state == HostToolAuthState::Ready {
                if let Some(bin) = resolve_binary_in_paths("codex", &self.config.search_paths) {
                    let probe_budget = self
                        .config
                        .per_tool_timeout
                        .min(Duration::from_millis(1800));
                    crate::codex::probe_codex_models_fast(
                        &bin,
                        self.config.home_dir.as_deref(),
                        probe_budget,
                        &self.redactor,
                    )
                    .await
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if codex_models.is_empty() {
                codex_models = crate::codex::default_codex_fallback_models();
            }
            models.extend(codex_models);
        }
        if let Some(droid) = items.iter().find(|i| i.tool == HostToolKind::Droid)
            && droid.installed
        {
            let mut droid_models = if droid.auth_state == HostToolAuthState::Ready {
                if let Some(bin) = resolve_binary_in_paths("droid", &self.config.search_paths) {
                    let probe_budget = self
                        .config
                        .per_tool_timeout
                        .min(Duration::from_millis(1800));
                    crate::droid_acp::probe_droid_models_fast(
                        &bin,
                        self.config.home_dir.as_deref(),
                        probe_budget,
                        &self.redactor,
                    )
                    .await
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if droid_models.is_empty() {
                droid_models = crate::droid_acp::default_droid_fallback_models();
            }
            models.extend(droid_models);
        }
        models
    }

    /// Discovers non-secret multi-subscription `Channel` descriptors (`S-19` / `B-03`).
    /// Only inspects directory metadata (`file_type().is_dir()`) and explicit config entries;
    /// NEVER reads any credential files or token payloads.
    async fn collect_discovered_channels(
        &self,
        items: &[HostToolProbeItem],
    ) -> Vec<HarnessChannelDescriptor> {
        let mut out: Vec<HarnessChannelDescriptor> = Vec::new();
        let harness_tool_pairs = [
            (HarnessKind::Claude, HostToolKind::Claude, "claude"),
            (HarnessKind::Codex, HostToolKind::Codex, "codex"),
            (HarnessKind::Agy, HostToolKind::Agy, "agy"),
            (HarnessKind::Droid, HostToolKind::Droid, "droid"),
        ];

        for (harness, tool, slug) in harness_tool_pairs {
            let installed = items.iter().any(|i| i.tool == tool && i.installed);
            if !installed {
                continue;
            }
            out.push(HarnessChannelDescriptor {
                harness,
                channel_id: "default".to_owned(),
                display_name: "默认订阅 (default)".to_owned(),
                is_default: true,
            });

            if let Some(ref home) = self.config.home_dir {
                let mut scan_roots = vec![home.join(".cc-agent-rs").join("channels").join(slug)];
                if harness == HarnessKind::Droid {
                    scan_roots.push(home.join(".factory").join("channels"));
                }
                for root in scan_roots {
                    if let Ok(mut rd) = tokio::fs::read_dir(&root).await {
                        while let Ok(Some(entry)) = rd.next_entry().await {
                            let is_dir = entry
                                .file_type()
                                .await
                                .ok()
                                .is_some_and(|ft| ft.is_dir());
                            if !is_dir {
                                continue;
                            }
                            let raw_name = entry.file_name().to_string_lossy().into_owned();
                            let trimmed = raw_name.trim();
                            if trimmed.is_empty()
                                || trimmed.starts_with('.')
                                || trimmed.eq_ignore_ascii_case("default")
                            {
                                continue;
                            }
                            let safe_id = self.redactor.redact_cow(trimmed).into_owned();
                            if !out
                                .iter()
                                .any(|c| c.harness == harness && c.channel_id == safe_id)
                            {
                                out.push(HarnessChannelDescriptor {
                                    harness,
                                    display_name: safe_id.clone(),
                                    channel_id: safe_id,
                                    is_default: false,
                                });
                            }
                        }
                    }
                }
            }
        }

        for configured in &self.config.channels {
            let trimmed = configured.channel_id.trim();
            if trimmed.is_empty() {
                continue;
            }
            let safe_id = self.redactor.redact_cow(trimmed).into_owned();
            let raw_display = if configured.display_name.trim().is_empty() {
                safe_id.clone()
            } else {
                configured.display_name.trim().to_owned()
            };
            let safe_display = self.redactor.redact_cow(&raw_display).into_owned();
            if let Some(existing) = out
                .iter_mut()
                .find(|c| c.harness == configured.harness && c.channel_id == safe_id)
            {
                existing.display_name = safe_display;
                existing.is_default = configured.is_default || safe_id == "default";
            } else {
                out.push(HarnessChannelDescriptor {
                    harness: configured.harness,
                    channel_id: safe_id.clone(),
                    display_name: safe_display,
                    is_default: configured.is_default || safe_id == "default",
                });
            }
        }

        let harness_order = |h: HarnessKind| match h {
            HarnessKind::Claude => 0u8,
            HarnessKind::Codex => 1,
            HarnessKind::Agy => 2,
            HarnessKind::Droid => 3,
        };
        out.sort_by(|a, b| {
            harness_order(a.harness)
                .cmp(&harness_order(b.harness))
                .then_with(|| b.is_default.cmp(&a.is_default))
                .then_with(|| a.channel_id.cmp(&b.channel_id))
        });
        out
    }

    async fn probe_service_active(&self) -> bool {
        if let Some(ref custom) = self.config.service_probe {
            let probe = Arc::clone(custom);
            return tokio::task::spawn_blocking(move || probe())
                .await
                .unwrap_or(false);
        }

        #[cfg(target_os = "macos")]
        {
            let mut cmd = Command::new("launchctl");
            cmd.args(["list", "com.ccagent.rs.daemon"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            tokio::time::timeout(Duration::from_secs(1), cmd.status())
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|s| s.success())
        }
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut sc = Command::new("sc.exe");
            sc.args(["query", "CCAgentRsDaemon"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .kill_on_drop(true);
            let scm_active = tokio::time::timeout(Duration::from_secs(1), sc.output())
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|o| {
                    o.status.success()
                        && String::from_utf8_lossy(&o.stdout).contains("RUNNING")
                });
            if scm_active {
                return true;
            }
            let mut pwsh = Command::new("powershell.exe");
            pwsh.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-ScheduledTask -TaskName 'CCAgentRsDaemon' -ErrorAction SilentlyContinue).State",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true);
            let pwsh_running = tokio::time::timeout(Duration::from_secs(1), pwsh.output())
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|o| {
                    o.status.success()
                        && String::from_utf8_lossy(&o.stdout)
                            .trim()
                            .eq_ignore_ascii_case("Running")
                });
            if pwsh_running {
                return true;
            }
            let mut schtasks = Command::new("schtasks.exe");
            schtasks
                .args(["/Query", "/TN", "CCAgentRsDaemon", "/FO", "CSV", "/NH"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .kill_on_drop(true);
            tokio::time::timeout(Duration::from_secs(1), schtasks.output())
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|o| {
                    if !o.status.success() {
                        return false;
                    }
                    let text = String::from_utf8_lossy(&o.stdout);
                    let lower = text.to_ascii_lowercase();
                    lower.contains("running")
                        || text.contains("正在运行")
                        || text.contains("実行中")
                        || lower.contains("wird ausgeführt")
                        || lower.contains("en cours")
                })
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            false
        }
    }

    async fn probe_single_tool(&self, tool: HostToolKind) -> HostToolProbeItem {
        let bin_name = tool_binary_name(tool);
        let Some(binary_path) = resolve_binary_in_paths(bin_name, &self.config.search_paths) else {
            return HostToolProbeItem {
                tool,
                installed: false,
                binary_path: None,
                version: None,
                auth_state: if tool == HostToolKind::Git {
                    HostToolAuthState::NotApplicable
                } else {
                    HostToolAuthState::AuthRequired
                },
                install_hint: Some(official_install_hint(tool).to_owned()),
                auth_hint: official_auth_hint(tool).map(str::to_owned),
            };
        };

        let path_str = self.redactor.redact(&binary_path.to_string_lossy());

        // Single per-tool budget (`3 s` default) covers BOTH `--version` and auth status (`S-07` §4.2)
        let probe_inner = async {
            let version = match self.run_tool_command(&binary_path, &["--version"]).await {
                CmdProbeResult::Completed { combined_out, .. } => {
                    let scrubbed = self.redactor.redact(&combined_out);
                    extract_semantic_version(&scrubbed)
                }
                CmdProbeResult::SpawnError => None,
            };
            let auth_state = self.probe_tool_auth(tool, &binary_path).await;
            (version, auth_state)
        };

        let (version, auth_state) =
            match tokio::time::timeout(self.config.per_tool_timeout, probe_inner).await {
                Ok(pair) => pair,
                Err(_) => (Some("探测超时".to_owned()), HostToolAuthState::Unknown),
            };

        let auth_hint = if auth_state == HostToolAuthState::AuthRequired {
            official_auth_hint(tool).map(str::to_owned)
        } else {
            None
        };

        HostToolProbeItem {
            tool,
            installed: true,
            binary_path: Some(path_str),
            version,
            auth_state,
            install_hint: None,
            auth_hint,
        }
    }

    async fn probe_tool_auth(&self, tool: HostToolKind, binary_path: &Path) -> HostToolAuthState {
        if tool == HostToolKind::Git {
            return HostToolAuthState::NotApplicable;
        }

        // Fast non-secret local auth marker check under `home_dir` (B-03: async metadata existence
        // only, never reads contents; skipped for `gh` where `gh auth status` is authoritative).
        if let Some(ref home) = self.config.home_dir
            && has_local_auth_marker(tool, home).await
        {
            return HostToolAuthState::Ready;
        }

        let args: &[&str] = match tool {
            HostToolKind::Gh => &["auth", "status"],
            HostToolKind::Codex => &["login", "status"],
            HostToolKind::Claude | HostToolKind::Agy | HostToolKind::Droid => &["auth", "status"],
            HostToolKind::Git => return HostToolAuthState::NotApplicable,
        };

        match self.run_tool_command(binary_path, args).await {
            CmdProbeResult::Completed { success, .. } => {
                if success {
                    HostToolAuthState::Ready
                } else {
                    HostToolAuthState::AuthRequired
                }
            }
            CmdProbeResult::SpawnError => HostToolAuthState::Unknown,
        }
    }

    async fn run_tool_command(&self, binary_path: &Path, args: &[&str]) -> CmdProbeResult {
        let mut cmd = Command::new(binary_path);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
        }
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        if !self.config.search_paths.is_empty() {
            let mut merged = self.config.search_paths.clone();
            if let Some(existing) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&existing) {
                    if !merged.contains(&dir) {
                        merged.push(dir);
                    }
                }
            }
            if let Ok(joined) = std::env::join_paths(&merged) {
                cmd.env("PATH", joined);
            }
        }

        match cmd.output().await {
            Ok(output) => {
                let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
                if !output.stderr.is_empty() {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(&String::from_utf8_lossy(&output.stderr));
                }
                CmdProbeResult::Completed {
                    success: output.status.success(),
                    combined_out: combined,
                }
            }
            Err(_) => CmdProbeResult::SpawnError,
        }
    }
}

enum CmdProbeResult {
    Completed { success: bool, combined_out: String },
    SpawnError,
}

pub fn tool_binary_name(tool: HostToolKind) -> &'static str {
    match tool {
        HostToolKind::Claude => "claude",
        HostToolKind::Codex => "codex",
        HostToolKind::Agy => "agy",
        HostToolKind::Droid => "droid",
        HostToolKind::Git => "git",
        HostToolKind::Gh => "gh",
    }
}

pub fn official_install_hint(tool: HostToolKind) -> &'static str {
    match tool {
        HostToolKind::Claude => "npm install -g @anthropic-ai/claude-code",
        HostToolKind::Codex => "npm install -g @openai/codex",
        HostToolKind::Agy => "brew install --cask antigravity",
        HostToolKind::Droid => "curl -fsSL https://app.factory.ai/cli | sh",
        HostToolKind::Git => {
            if cfg!(target_os = "windows") {
                "winget install --id Git.Git -e"
            } else if cfg!(target_os = "macos") {
                "xcode-select --install"
            } else {
                "sudo apt install -y git"
            }
        }
        HostToolKind::Gh => {
            if cfg!(target_os = "windows") {
                "winget install --id GitHub.cli -e"
            } else if cfg!(target_os = "macos") {
                "brew install gh"
            } else {
                "sudo apt install -y gh"
            }
        }
    }
}

pub fn official_auth_hint(tool: HostToolKind) -> Option<&'static str> {
    match tool {
        HostToolKind::Claude => Some("claude login"),
        HostToolKind::Codex => Some("codex login"),
        HostToolKind::Agy => Some("agy login"),
        HostToolKind::Droid => Some("droid login"),
        HostToolKind::Gh => Some("gh auth login"),
        HostToolKind::Git => None,
    }
}

async fn has_local_auth_marker(tool: HostToolKind, home: &Path) -> bool {
    // Only check dedicated credential marker files (not general settings like `.claude.json`
    // or `.config/gh/hosts.yml` which may exist when logged out or expired).
    let candidates: &[&str] = match tool {
        HostToolKind::Claude => &[".claude/.credentials.json"],
        HostToolKind::Codex => &[".codex/auth.json"],
        HostToolKind::Agy => &[
            ".gemini/antigravity/auth.json",
            ".config/antigravity/auth.json",
        ],
        HostToolKind::Droid => &[".factory/auth.json"],
        HostToolKind::Gh | HostToolKind::Git => &[],
    };
    for rel in candidates {
        if let Ok(meta) = tokio::fs::metadata(home.join(rel)).await
            && meta.is_file()
            && meta.len() > 0
        {
            return true;
        }
    }
    false
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_executable_candidates(bin_name: &str) -> Vec<String> {
    let lower = bin_name.to_ascii_lowercase();
    if lower.ends_with(".exe")
        || lower.ends_with(".cmd")
        || lower.ends_with(".bat")
        || lower.ends_with(".com")
    {
        return vec![bin_name.to_owned()];
    }
    [".exe", ".cmd", ".bat", ".com"]
        .into_iter()
        .map(|ext| format!("{bin_name}{ext}"))
        .collect()
}

pub(crate) fn resolve_binary_in_paths(bin_name: &str, search_paths: &[PathBuf]) -> Option<PathBuf> {
    for dir in search_paths {
        #[cfg(target_os = "windows")]
        {
            for cand_name in windows_executable_candidates(bin_name) {
                let candidate = dir.join(cand_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            use std::os::unix::fs::PermissionsExt;
            let candidate = dir.join(bin_name);
            if let Ok(meta) = std::fs::metadata(&candidate)
                && meta.is_file()
                && (meta.permissions().mode() & 0o111) != 0
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// Extracts a clean semantic version string (e.g. `2.49.0` or `1.0.24-beta.1`) from CLI output.
pub fn extract_semantic_version(raw: &str) -> Option<String> {
    for token in raw.split_whitespace() {
        let cleaned = token
            .trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':' | '"' | '\''))
            .trim_start_matches(['v', 'V']);
        let core = cleaned.split(['-', '+']).next().unwrap_or("");
        let parts: Vec<&str> = core.split('.').collect();
        if (2..=4).contains(&parts.len())
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(cleaned.to_owned());
        }
    }
    raw.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(64).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_semantic_version_handles_common_cli_outputs() {
        assert_eq!(
            extract_semantic_version("git version 2.49.0 (Apple Git-155)"),
            Some("2.49.0".to_owned())
        );
        assert_eq!(
            extract_semantic_version("2.1.38 (Claude Code)"),
            Some("2.1.38".to_owned())
        );
        assert_eq!(
            extract_semantic_version("gh version 2.67.0 (2025-02-11)\nhttps://github.com/cli/cli"),
            Some("2.67.0".to_owned())
        );
        assert_eq!(
            extract_semantic_version("codex-cli v0.42.1-rc.2"),
            Some("0.42.1-rc.2".to_owned())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_path_prober_detects_versions_auth_and_isolates_single_tool_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = std::env::temp_dir().join(format!(
            "cc_doctor_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let bin_dir = tmp.join("bin");
        let home_dir = tmp.join("home");
        std::fs::create_dir_all(&bin_dir).expect("bin dir");
        std::fs::create_dir_all(&home_dir).expect("home dir");

        let write_script = |name: &str, body: &str| {
            let p = bin_dir.join(name);
            std::fs::write(&p, body).expect("write fake cli");
            let mut perms = std::fs::metadata(&p).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&p, perms).expect("chmod");
            // Warm up vnode cache so macOS syspolicyd first-launch scan doesn't skew per-tool timeout
            let _ = std::process::Command::new(&p).arg("--warmup").output();
        };

        write_script(
            "git",
            "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\necho 'git version 2.48.1'\n",
        );
        write_script(
            "claude",
            "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nif [ \"$1\" = \"--version\" ]; then echo '2.1.38 (Claude Code)'; exit 0; fi\nif [ \"$1\" = \"auth\" ]; then echo 'authenticated'; exit 0; fi\nexit 1\n",
        );
        write_script(
            "gh",
            "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nif [ \"$1\" = \"--version\" ]; then echo 'gh version 2.66.0'; exit 0; fi\necho 'not logged in' >&2; exit 1\n",
        );
        // Hanging tool (`codex`) MUST time out locally without dragging down the whole report!
        write_script(
            "codex",
            "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nexec sleep 5\n",
        );

        let prober = HostDoctorProber::new(
            DoctorProbeConfig::isolated(vec![bin_dir.clone()], home_dir.clone())
                .with_per_tool_timeout(Duration::from_millis(400))
                .with_overall_timeout(Duration::from_secs(5))
                .with_service_probe(|| true),
        );

        let report = prober
            .probe_report("host-test-01", 1_760_000_000_000)
            .await
            .expect("single tool timeout must not fail whole report");
        assert!(report.service_active);
        let items: Vec<HostToolProbeItem> =
            serde_json::from_str(&report.tools_json).expect("decode tools_json");
        assert_eq!(items.len(), 6);

        let find = |kind: HostToolKind| items.iter().find(|i| i.tool == kind).unwrap();

        let git = find(HostToolKind::Git);
        assert!(git.installed);
        assert_eq!(git.version.as_deref(), Some("2.48.1"));
        assert_eq!(git.auth_state, HostToolAuthState::NotApplicable);

        let claude = find(HostToolKind::Claude);
        assert!(claude.installed);
        assert_eq!(claude.version.as_deref(), Some("2.1.38"));
        assert_eq!(claude.auth_state, HostToolAuthState::Ready);
        assert!(claude.auth_hint.is_none());

        let gh = find(HostToolKind::Gh);
        assert!(gh.installed);
        assert_eq!(gh.version.as_deref(), Some("2.66.0"));
        assert_eq!(gh.auth_state, HostToolAuthState::AuthRequired);
        assert_eq!(gh.auth_hint.as_deref(), Some("gh auth login"));

        let codex = find(HostToolKind::Codex);
        assert!(codex.installed);
        assert_eq!(codex.version.as_deref(), Some("探测超时"));
        assert_eq!(codex.auth_state, HostToolAuthState::Unknown);

        let agy = find(HostToolKind::Agy);
        assert!(!agy.installed);
        assert!(agy.install_hint.is_some());

        // Overall budget timeout MUST return structured ErrorCode::HostDoctorTimeout
        let strict_prober = HostDoctorProber::new(
            DoctorProbeConfig::isolated(vec![bin_dir], home_dir)
                .with_per_tool_timeout(Duration::from_secs(2))
                .with_overall_timeout(Duration::from_millis(120))
                .with_service_probe(|| true),
        );
        let timeout_err = strict_prober
            .probe_report("host-test-01", 1_760_000_000_001)
            .await
            .unwrap_err();
        assert_eq!(timeout_err.code, ErrorCode::HostDoctorTimeout);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn prober_redacts_secret_in_binary_path_and_caps_combined_version_plus_auth_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let secret_token = concat!("gh", "p_1234567890abcdefghijklmnopqrstuvwxyz12");
        let tmp = std::env::temp_dir().join(format!(
            "cc_doctor_sec_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let bin_dir = tmp.join(secret_token).join("bin");
        let home_dir = tmp.join("home");
        std::fs::create_dir_all(&bin_dir).expect("bin dir");
        std::fs::create_dir_all(&home_dir).expect("home dir");

        let write_script = |name: &str, body: &str| {
            let p = bin_dir.join(name);
            std::fs::write(&p, body).expect("write fake cli");
            let mut perms = std::fs::metadata(&p).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&p, perms).expect("chmod");
            let _ = std::process::Command::new(&p).arg("--warmup").output();
        };

        write_script(
            "git",
            "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\necho 'git version 2.49.0'\n",
        );
        // `--version` succeeds after 150 ms, then `auth status` hangs -> MUST still time out
        // under a single `per_tool_timeout` (400 ms), never 2 × per_tool_timeout (`I-05` #2).
        write_script(
            "droid",
            "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nif [ \"$1\" = \"--version\" ]; then sleep 0.15; echo '0.28.4'; exit 0; fi\nexec sleep 5\n",
        );

        let prober = HostDoctorProber::new(
            DoctorProbeConfig::isolated(vec![bin_dir], home_dir)
                .with_per_tool_timeout(Duration::from_millis(400))
                .with_overall_timeout(Duration::from_secs(5))
                .with_service_probe(|| true),
        );

        let started = std::time::Instant::now();
        let report = prober
            .probe_report("host-sec-01", 1_760_000_000_010)
            .await
            .expect("probe report");
        let elapsed = started.elapsed();

        // Single combined timeout (400 ms) must finish well under 2 × 400 ms (= 800 ms)
        assert!(
            elapsed < Duration::from_millis(750),
            "combined version+auth probe took {elapsed:?}, expected < 750ms"
        );
        assert!(
            !report.tools_json.contains(secret_token),
            "raw secret leaked into tools_json: {}",
            report.tools_json
        );

        let items: Vec<HostToolProbeItem> =
            serde_json::from_str(&report.tools_json).expect("decode tools_json");
        let git = items.iter().find(|i| i.tool == HostToolKind::Git).unwrap();
        let git_path = git.binary_path.as_deref().unwrap_or("");
        assert!(
            git_path.contains("[REDACTED"),
            "expected [REDACTED] in binary_path, got: {git_path}"
        );
        assert!(!git_path.contains(secret_token));

        let droid = items
            .iter()
            .find(|i| i.tool == HostToolKind::Droid)
            .unwrap();
        assert!(droid.installed);
        assert_eq!(droid.version.as_deref(), Some("探测超时"));
        assert_eq!(droid.auth_state, HostToolAuthState::Unknown);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_executable_candidates_never_picks_extensionless_posix_npm_shim() {
        assert_eq!(
            windows_executable_candidates("claude"),
            vec!["claude.exe", "claude.cmd", "claude.bat", "claude.com"]
        );
        assert_eq!(windows_executable_candidates("git.EXE"), vec!["git.EXE"]);
        assert_eq!(
            windows_executable_candidates("codex.cmd"),
            vec!["codex.cmd"]
        );
    }
}
