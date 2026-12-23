//! Production Factory Droid ACP CLI Harness Adapter (`S-19` / `SR-05` / `UC-09` / `B-03`).
//!
//! Drives local `droid exec --output-format acp` via standard JSON-RPC 2.0 ACP 1.26
//! (`agent-client-protocol-schema`), sharing the hardened zero-`unsafe` / zero-`Value`
//! ACP runtime engine with [`crate::AgyAcpAdapter`] while enforcing Droid-specific invariants:
//! - Hard **`>= 15 s`** cold-boot budget (`MIN_DROID_BOOT_TIMEOUT = 15 s`, default `18 s`) to
//!   absorb observed `5.7–8.3 s` Droid cold-boot latency without false `HARNESS_BOOT_TIMEOUT`s.
//! - Multi-subscription `Channel` isolation strictly via `FACTORY_CONFIG_DIR` (`B-03` — never
//!   reads, stores, or transmits `FACTORY_API_KEY`, OAuth tokens, or cookies).
//! - Dynamic model discovery & bidirectional alias normalization (`opus-5.5` <-> `claude-opus-5-5`)
//!   verified against `droid 0.228.0`, forwarding unknown upstream models verbatim.
//! - Native ACP `ContentBlock::Image`, reverse `session/request_permission` (Layer-0 unbypassable
//!   even in `FullAuto` -> Layer-1 AST -> `ApprovalCard` + 30-min hibernation), two-branch
//!   `SoftPreempt`, per-channel `QuotaUpdated` / `probe_quota`, and read-only `/handoff` extraction.

use crate::agy_acp::{AgyAcpAdapter, AgyAcpAdapterConfig, probe_acp_models_fast};
use crate::claude::DEFAULT_MAX_LINE_BYTES;
use crate::doctor::DoctorProbeConfig;
use crate::harness::{
    AdapterCancelToken, AdapterError, EventSink, HarnessAdapter, HarnessCapabilities, QuotaSample,
    SteerReceiver, TurnOutcome, TurnSpec,
};
use crate::safety_guard::{CommandSafetyGuard, ConstitutionalSafetyGuard};
use cc_crypto::SecretRedactor;
use cc_protocol::{EffortLevel, HarnessKind, HarnessModelDescriptor};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Minimum enforced production cold-boot timeout floor for Factory Droid ACP (`SR-05` & `S-19`).
pub const MIN_DROID_BOOT_TIMEOUT: Duration = Duration::from_secs(15);

/// Default cold-boot timeout for Factory Droid ACP (`18 s`, safely above the `15 s` floor).
pub const DEFAULT_DROID_BOOT_TIMEOUT: Duration = Duration::from_secs(18);

/// Default `SoftPreemptResume` wait budget for an in-flight mutating tool (`FD-2` §2.1).
pub const DEFAULT_DROID_SOFT_PREEMPT_BUDGET: Duration = Duration::from_secs(10);

const DEFAULT_DROID_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_DROID_HANDOFF_TIMEOUT: Duration = Duration::from_secs(30);
const DROID_ACP_ARGS: &[&str] = &["exec", "--output-format", "acp"];

/// Runtime configuration for [`DroidAcpAdapter`].
#[derive(Clone)]
pub struct DroidAcpAdapterConfig {
    /// Optional explicit executable path (used in vertical tests with programmable fake `droid`).
    pub binary_override: Option<PathBuf>,
    /// Candidate directories searched when `binary_override` is `None`.
    pub search_paths: Vec<PathBuf>,
    /// Optional `HOME` / `USERPROFILE` directory.
    pub home_dir: Option<PathBuf>,
    /// Optional `~/.cc-agent-rs/pids` directory for `OrphanPgidRecord` persistence (`S-10`).
    pub pids_dir: Option<PathBuf>,
    /// Layer-0 Constitutional Safety Guard (defaults to [`ConstitutionalSafetyGuard`]).
    pub safety_guard: Arc<dyn CommandSafetyGuard>,
    /// Hard single-line & per-tool output byte ceiling (defaults to `4 MiB`).
    pub max_line_bytes: usize,
    /// Cold-boot timeout covering `initialize` + `session/new|load` (clamped `>= 15 s` in production).
    pub boot_timeout: Duration,
    /// Maximum wait for an in-flight mutating tool during `SoftPreempt` (defaults to `10 s`).
    pub soft_preempt_wait_budget: Duration,
    /// Timeout for `probe_capabilities`.
    pub probe_timeout: Duration,
    /// Extra environment variables forwarded to the subprocess.
    pub extra_env: Vec<(String, String)>,
    /// Per-subscription isolated `FACTORY_CONFIG_DIR` mapping (`channel_id -> PathBuf`, `B-03`).
    pub channel_dirs: HashMap<String, PathBuf>,
}

impl std::fmt::Debug for DroidAcpAdapterConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DroidAcpAdapterConfig")
            .field("binary_override", &self.binary_override)
            .field("search_paths_len", &self.search_paths.len())
            .field("home_dir", &self.home_dir)
            .field("pids_dir", &self.pids_dir)
            .field("max_line_bytes", &self.max_line_bytes)
            .field("boot_timeout", &self.boot_timeout)
            .field("soft_preempt_wait_budget", &self.soft_preempt_wait_budget)
            .field("channel_dirs_len", &self.channel_dirs.len())
            .finish()
    }
}

impl DroidAcpAdapterConfig {
    pub fn system_default() -> Self {
        let probe = DoctorProbeConfig::system_default();
        Self {
            binary_override: None,
            search_paths: probe.search_paths,
            home_dir: probe.home_dir,
            pids_dir: Some(crate::process_guard::default_daemon_pids_dir()),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            boot_timeout: DEFAULT_DROID_BOOT_TIMEOUT,
            soft_preempt_wait_budget: DEFAULT_DROID_SOFT_PREEMPT_BUDGET,
            probe_timeout: DEFAULT_DROID_PROBE_TIMEOUT,
            extra_env: Vec::new(),
            channel_dirs: HashMap::new(),
        }
    }

    pub fn with_binary(binary: PathBuf) -> Self {
        Self {
            binary_override: Some(binary),
            search_paths: Vec::new(),
            home_dir: None,
            pids_dir: None,
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            boot_timeout: DEFAULT_DROID_BOOT_TIMEOUT,
            soft_preempt_wait_budget: DEFAULT_DROID_SOFT_PREEMPT_BUDGET,
            probe_timeout: DEFAULT_DROID_PROBE_TIMEOUT,
            extra_env: Vec::new(),
            channel_dirs: HashMap::new(),
        }
    }

    pub fn with_home_dir(mut self, home_dir: PathBuf) -> Self {
        self.home_dir = Some(home_dir);
        self
    }

    pub fn with_pids_dir(mut self, pids_dir: PathBuf) -> Self {
        self.pids_dir = Some(pids_dir);
        self
    }

    pub fn with_safety_guard(mut self, guard: Arc<dyn CommandSafetyGuard>) -> Self {
        self.safety_guard = guard;
        self
    }

    /// Sets the production cold-boot timeout, enforcing the **`>= 15 s`** hard floor (`SR-05`).
    pub fn with_boot_timeout(mut self, timeout: Duration) -> Self {
        self.boot_timeout = timeout.max(MIN_DROID_BOOT_TIMEOUT);
        self
    }

    /// Test-only escape hatch allowing deterministic `< 1 s` boot-timeout integration tests
    /// without waiting 15 wall-clock seconds.
    #[doc(hidden)]
    pub fn with_boot_timeout_unchecked_for_test(mut self, timeout: Duration) -> Self {
        self.boot_timeout = timeout;
        self
    }

    pub fn with_soft_preempt_wait_budget(mut self, budget: Duration) -> Self {
        self.soft_preempt_wait_budget = budget;
        self
    }

    pub fn with_max_line_bytes(mut self, max_line_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes.max(1024);
        self
    }

    pub fn with_extra_env(mut self, extra_env: Vec<(String, String)>) -> Self {
        self.extra_env = extra_env;
        self
    }

    /// Registers an isolated `FACTORY_CONFIG_DIR` for a subscription `channel_id` (`B-03`).
    pub fn with_channel_dir(mut self, channel_id: impl Into<String>, config_dir: PathBuf) -> Self {
        let ch = channel_id.into();
        if !ch.trim().is_empty() {
            self.channel_dirs.insert(ch.trim().to_owned(), config_dir);
        }
        self
    }

    fn into_shared_acp_config(self) -> AgyAcpAdapterConfig {
        AgyAcpAdapterConfig {
            binary_override: self.binary_override,
            search_paths: self.search_paths,
            home_dir: self.home_dir,
            pids_dir: self.pids_dir,
            safety_guard: self.safety_guard,
            max_line_bytes: self.max_line_bytes,
            boot_timeout: self.boot_timeout,
            soft_preempt_wait_budget: self.soft_preempt_wait_budget,
            probe_timeout: self.probe_timeout,
            handoff_timeout: DEFAULT_DROID_HANDOFF_TIMEOUT,
            harness_kind: HarnessKind::Droid,
            binary_name: "droid",
            acp_args: DROID_ACP_ARGS,
            extra_env: self.extra_env,
            channel_dirs: self.channel_dirs,
        }
    }
}

/// Production Factory Droid ACP 1.26 adapter implementing [`HarnessAdapter`] (`S-19`).
#[derive(Clone)]
pub struct DroidAcpAdapter {
    inner: AgyAcpAdapter,
}

impl DroidAcpAdapter {
    pub fn new(config: DroidAcpAdapterConfig) -> Self {
        Self {
            inner: AgyAcpAdapter::new(config.into_shared_acp_config()),
        }
    }

    pub fn system_default() -> Self {
        Self::new(DroidAcpAdapterConfig::system_default())
    }

    pub fn with_channel_dir(mut self, channel_id: impl Into<String>, config_dir: PathBuf) -> Self {
        self.inner = self.inner.with_channel_dir(channel_id, config_dir);
        self
    }

    pub fn resolve_binary(&self) -> Option<PathBuf> {
        self.inner.resolve_binary()
    }

    /// Probes live Droid models via `droid exec --output-format acp` (`initialize` + `session/new`).
    pub async fn probe_discovered_models(
        &self,
    ) -> Result<Vec<HarnessModelDescriptor>, AdapterError> {
        self.inner.probe_discovered_models().await
    }
}

impl HarnessAdapter for DroidAcpAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Droid
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        self.inner.probe_capabilities().await
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        self.inner.run_turn(spec, sink, steer_rx, cancel).await
    }

    async fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        self.inner
            .extract_authoritative_handoff(session_anchor, worktree)
            .await
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        self.inner.probe_quota().await
    }
}

// ============================================================================
// Factory Droid Model Catalog, Bidirectional Alias Normalization & Effort Clamping
// ============================================================================

/// Graceful fallback Factory Droid model descriptors verified against `droid 0.228.0`.
/// Never treated as a closed hardcoded allowlist (`B-03`): unknown upstream IDs pass verbatim.
pub fn default_droid_fallback_models() -> Vec<HarnessModelDescriptor> {
    vec![
        HarnessModelDescriptor {
            harness: HarnessKind::Droid,
            canonical_id: "claude-opus-5-5".to_owned(),
            display_name: "Opus 5.5".to_owned(),
            aliases: vec![
                "opus-5.5".to_owned(),
                "opus-5-5".to_owned(),
                "claude-opus-5.5".to_owned(),
            ],
            supported_efforts: vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
                EffortLevel::Max,
            ],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Droid,
            canonical_id: "gpt-5.6-sol".to_owned(),
            display_name: "GPT-5.6 Sol".to_owned(),
            aliases: vec!["gpt-5-6-sol".to_owned(), "sol".to_owned()],
            supported_efforts: vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
                EffortLevel::Max,
            ],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Droid,
            canonical_id: "claude-sonnet-4-6".to_owned(),
            display_name: "Sonnet 4.6".to_owned(),
            aliases: vec!["sonnet-4.6".to_owned(), "claude-sonnet-4.6".to_owned()],
            supported_efforts: vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Max,
            ],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Droid,
            canonical_id: "gemini-3.1-pro-preview".to_owned(),
            display_name: "Gemini 3.1 Pro".to_owned(),
            aliases: vec!["gemini-3.1-pro".to_owned()],
            supported_efforts: vec![EffortLevel::Low, EffortLevel::Medium, EffortLevel::High],
            supports_images: true,
        },
    ]
}

fn droid_alias_key(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace(['_', '.', ' '], "-")
}

/// Bidirectionally normalizes a requested Droid model identifier (e.g. `opus-5.5` <-> `claude-opus-5-5`)
/// while forwarding unknown upstream model IDs verbatim (`S-19` §一 #1 / `B-03`).
pub fn normalize_droid_model_id(requested: &str, catalog: &[HarnessModelDescriptor]) -> String {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return catalog
            .first()
            .map(|m| m.canonical_id.clone())
            .unwrap_or_else(|| "claude-opus-5-5".to_owned());
    }
    let req_key = droid_alias_key(trimmed);

    if let Some(found) = catalog
        .iter()
        .find(|m| droid_alias_key(&m.canonical_id) == req_key)
    {
        return found.canonical_id.clone();
    }
    if let Some(found) = catalog.iter().find(|m| {
        droid_alias_key(&m.display_name) == req_key
            || m.aliases.iter().any(|a| droid_alias_key(a) == req_key)
    }) {
        return found.canonical_id.clone();
    }
    if req_key == "opus-5-5" || req_key == "claude-opus-5-5" {
        if let Some(found) = catalog
            .iter()
            .find(|m| droid_alias_key(&m.canonical_id).contains("opus-5-5"))
        {
            return found.canonical_id.clone();
        }
        return "claude-opus-5-5".to_owned();
    }
    trimmed.to_owned()
}

fn effort_rank(e: EffortLevel) -> u8 {
    match e {
        EffortLevel::Low => 1,
        EffortLevel::Medium => 2,
        EffortLevel::High => 3,
        EffortLevel::Xhigh => 4,
        EffortLevel::Max => 5,
    }
}

/// Deterministically clamps a requested `EffortLevel` to a Droid model's supported capability bounds.
pub fn clamp_droid_effort(requested: EffortLevel, supported: &[EffortLevel]) -> EffortLevel {
    if supported.is_empty() || supported.contains(&requested) {
        return requested;
    }
    let req_rank = effort_rank(requested);
    if let Some(lower) = supported
        .iter()
        .copied()
        .filter(|e| effort_rank(*e) <= req_rank)
        .max_by_key(|e| effort_rank(*e))
    {
        return lower;
    }
    supported
        .iter()
        .copied()
        .min_by_key(|e| effort_rank(*e))
        .unwrap_or(EffortLevel::High)
}

/// Fast bounded `droid exec --output-format acp` model discovery used by `HostDoctorProber`
/// and `DroidAcpAdapter::probe_discovered_models` (`S-19` §一 #1).
pub async fn probe_droid_models_fast(
    binary: &Path,
    home_dir: Option<&Path>,
    timeout: Duration,
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    probe_acp_models_fast(
        HarnessKind::Droid,
        binary,
        DROID_ACP_ARGS,
        home_dir,
        &[],
        timeout,
        redactor,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_boot_timeout_enforces_15s_floor() {
        let default_cfg = DroidAcpAdapterConfig::system_default();
        assert!(default_cfg.boot_timeout >= MIN_DROID_BOOT_TIMEOUT);

        let clamped = DroidAcpAdapterConfig::with_binary(PathBuf::from("/usr/bin/true"))
            .with_boot_timeout(Duration::from_secs(5));
        assert_eq!(clamped.boot_timeout, Duration::from_secs(15));

        let higher = DroidAcpAdapterConfig::with_binary(PathBuf::from("/usr/bin/true"))
            .with_boot_timeout(Duration::from_secs(25));
        assert_eq!(higher.boot_timeout, Duration::from_secs(25));
    }

    #[test]
    fn droid_alias_normalization_and_effort_clamping_work_bidirectionally() {
        let catalog = default_droid_fallback_models();
        assert_eq!(
            normalize_droid_model_id("opus-5.5", &catalog),
            "claude-opus-5-5"
        );
        assert_eq!(
            normalize_droid_model_id("claude-opus-5.5", &catalog),
            "claude-opus-5-5"
        );
        assert_eq!(
            normalize_droid_model_id("Opus 5.5", &catalog),
            "claude-opus-5-5"
        );
        assert_eq!(
            normalize_droid_model_id("gpt-5-6-sol", &catalog),
            "gpt-5.6-sol"
        );
        assert_eq!(
            normalize_droid_model_id("future-droid-model-v9", &catalog),
            "future-droid-model-v9"
        );

        let gemini_efforts = &[EffortLevel::Low, EffortLevel::Medium, EffortLevel::High];
        assert_eq!(
            clamp_droid_effort(EffortLevel::Max, gemini_efforts),
            EffortLevel::High
        );
        assert_eq!(
            clamp_droid_effort(EffortLevel::Xhigh, gemini_efforts),
            EffortLevel::High
        );
    }
}
