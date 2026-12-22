use anyhow::{Result, anyhow, bail};
use ignore::WalkBuilder;
use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use syntect::easy::HighlightLines;
use syntect::highlighting::ThemeSet;
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

pub struct Sr0708Report {
    pub pty_probes: usize,
    pub pty_echo_p50_ms: f64,
    pub pty_echo_p95_ms: f64,
    pub pty_echo_p99_ms: f64,
    pub grandchild_pid: i32,
    pub grandchild_survived: bool,
    pub repo_files: usize,
    pub walk_incremental_dirty_ms: f64,
    pub walk_incremental_dirty_detected: usize,
    pub walk_parallel_ms: f64,
    pub walk_parallel_blake3_ms: f64,
    pub git_status_v2_ms: f64,
    pub git_status_changed_detected: usize,
    pub diff_lines: usize,
    pub imara_diff_ms: f64,
    pub imara_hunks: usize,
    pub syntect_load_ms: f64,
    pub syntect_grammar_warmup_ms: f64,
    pub syntect_viewport_80_ms: f64,
    pub first_paint_diff_plus_viewport_ms: f64,
    pub syntect_changed_hunks_ms: f64,
    pub syntect_changed_lines: usize,
    pub total_diff_plus_highlight_ms: f64,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn bench_pty_echo() -> Result<(usize, f64, f64, f64)> {
    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    let mut cmd = CommandBuilder::new("/bin/sh");
    cmd.args(["-c", "stty raw -echo; printf 'R'; exec cat"]);
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;

    // Wait for single ready byte 'R' emitted after stty raw -echo
    let mut ready = [0u8; 1];
    loop {
        reader.read_exact(&mut ready)?;
        if ready[0] == b'R' {
            break;
        }
    }

    // 5 warmup round-trips so child `cat` and kernel PTY buffers are hot before timing
    let mut echo_buf = [0u8; 16];
    for w in 0..5usize {
        let frame = format!("CC_PTY_WARM_{w:03}!");
        writer.write_all(frame.as_bytes())?;
        writer.flush()?;
        reader.read_exact(&mut echo_buf)?;
        if echo_buf != frame.as_bytes() {
            bail!("PTY warmup echo mismatch");
        }
    }

    let probes = 200usize;
    let mut lats = Vec::with_capacity(probes);
    for i in 0..probes {
        let frame = format!("CC_PTY_PING_{i:03}!");
        debug_assert_eq!(frame.len(), 16);
        let t0 = Instant::now();
        writer.write_all(frame.as_bytes())?;
        writer.flush()?;
        reader.read_exact(&mut echo_buf)?;
        lats.push(t0.elapsed().as_secs_f64() * 1000.0);
        if echo_buf != frame.as_bytes() {
            bail!(
                "PTY echo mismatch on probe {i}: got {:?}",
                String::from_utf8_lossy(&echo_buf)
            );
        }
    }

    let _ = child.kill();
    let _ = child.wait();

    lats.sort_by(|a, b| a.total_cmp(b));
    let p50 = percentile(&lats, 0.50);
    let p95 = percentile(&lats, 0.95);
    let p99 = percentile(&lats, 0.99);
    Ok((probes, p50, p95, p99))
}

fn verify_unix_process_group_reaping() -> Result<(i32, bool)> {
    let dir = tempfile::tempdir()?;
    let pid_file = dir.path().join("grandchild.pid");
    let script = format!("sh -c 'echo $$ > \"{}\"; exec sleep 30'", pid_file.display());

    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);

    let mut child = cmd.spawn()?;
    let pgid = child.id() as libc::pid_t;

    // Wait up to 2s for grandchild PID file
    let deadline = Instant::now() + Duration::from_secs(2);
    let grandchild_pid: i32 = loop {
        if let Ok(s) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = s.trim().parse::<i32>()
        {
            break pid;
        }
        if Instant::now() > deadline {
            let _ = unsafe { libc::killpg(pgid, libc::SIGKILL) };
            let _ = child.wait();
            bail!("grandchild PID file never appeared");
        }
        std::thread::sleep(Duration::from_millis(5));
    };

    // Confirm grandchild is alive before killpg
    let alive_before = unsafe { libc::kill(grandchild_pid, 0) } == 0;
    if !alive_before {
        let _ = unsafe { libc::killpg(pgid, libc::SIGKILL) };
        let _ = child.wait();
        bail!("grandchild {grandchild_pid} was not alive before killpg");
    }

    // Kill entire process group
    let kill_rc = unsafe { libc::killpg(pgid, libc::SIGKILL) };
    if kill_rc != 0 {
        bail!("killpg({pgid}) failed: {}", std::io::Error::last_os_error());
    }
    let _ = child.wait()?;

    // Verify grandchild is completely dead within 50 ms
    std::thread::sleep(Duration::from_millis(30));
    let survived = unsafe { libc::kill(grandchild_pid, 0) } == 0;
    if survived {
        let _ = unsafe { libc::kill(grandchild_pid, libc::SIGKILL) };
        bail!("SR-07 Pass Gate FAILED: grandchild PID {grandchild_pid} survived killpg");
    }
    Ok((grandchild_pid, survived))
}

fn bench_50k_git_repo() -> Result<(usize, f64, usize, f64, f64, f64, usize)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();

    // Initialize git repo
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .status()?;
    if !status.success() {
        bail!("git init failed");
    }
    Command::new("git")
        .args(["config", "user.email", "spike@cc-agent-rs.local"])
        .current_dir(root)
        .status()?;
    Command::new("git")
        .args(["config", "user.name", "Spike Runner"])
        .current_dir(root)
        .status()?;
    std::fs::write(root.join(".gitignore"), "target/\n")?;

    // Create 50,000 tracked files (100 dirs x 500 files) in parallel using 8 threads
    let dirs = 100usize;
    let files_per_dir = 500usize;
    let total_files = dirs * files_per_dir;

    let mut handles = Vec::new();
    for worker in 0..8 {
        let root_buf = root.to_path_buf();
        handles.push(std::thread::spawn(move || -> Result<()> {
            for d in (worker..dirs).step_by(8) {
                let sub = root_buf.join(format!("pkg_{d:03}"));
                std::fs::create_dir_all(&sub)?;
                for f in 0..files_per_dir {
                    let p = sub.join(format!("mod_{f:03}.rs"));
                    std::fs::write(p, format!("pub const ID: usize = {};\n", d * 1000 + f))?;
                }
            }
            Ok(())
        }));
    }
    for h in handles {
        h.join().map_err(|_| anyhow!("file gen thread panicked"))??;
    }

    // Also add 500 ignored files in target/
    let target_dir = root.join("target/debug");
    std::fs::create_dir_all(&target_dir)?;
    for i in 0..500 {
        std::fs::write(target_dir.join(format!("artifact_{i}.o")), b"ignored")?;
    }

    // Stage and commit all 50,000 files so git status reflects a real tracked repository
    let add_st = Command::new("git")
        .args(["add", "."])
        .current_dir(root)
        .status()?;
    if !add_st.success() {
        bail!("git add failed");
    }
    let commit_st = Command::new("git")
        .args(["commit", "-q", "--no-gpg-sign", "-m", "seed 50k files"])
        .current_dir(root)
        .status()?;
    if !commit_st.success() {
        bail!("git commit failed");
    }

    // Warm up git index once and build baseline (len, mtime_nanos) snapshot before mutating 20 + 10 files
    let _ = Command::new("git")
        .args(["status", "--porcelain=v2", "-z"])
        .current_dir(root)
        .output()?;

    let baseline_map = Arc::new(Mutex::new(HashMap::<PathBuf, (u64, u128)>::with_capacity(
        total_files + 16,
    )));
    WalkBuilder::new(root)
        .threads(num_cpus_approx())
        .build_parallel()
        .run(|| {
            let baseline_map = baseline_map.clone();
            Box::new(move |entry| {
                if let Ok(e) = entry
                    && e.file_type().is_some_and(|ft| ft.is_file())
                    && let Ok(meta) = e.metadata()
                {
                    let mtime_ns = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    baseline_map
                        .lock()
                        .unwrap()
                        .insert(e.into_path(), (meta.len(), mtime_ns));
                }
                ignore::WalkState::Continue
            })
        });
    let baseline = Arc::new(
        Arc::try_unwrap(baseline_map)
            .expect("unique baseline Arc")
            .into_inner()
            .unwrap(),
    );

    // Mutate 20 files + create 10 untracked files
    for i in 0..20 {
        let p = root.join(format!("pkg_{:03}/mod_000.rs", i));
        std::fs::write(p, format!("pub const ID: usize = {}; // modified\n", i))?;
    }
    for i in 0..10 {
        let p = root.join(format!("pkg_000/untracked_{i}.rs"));
        std::fs::write(p, "pub fn fresh() {}\n")?;
    }

    // 0. Benchmark ignore::WalkParallel incremental dirty-state fingerprint (stat mtime+len, BLAKE3 only dirty/new)
    let t_inc = Instant::now();
    let dirty_count = Arc::new(AtomicUsize::new(0));
    WalkBuilder::new(root)
        .threads(num_cpus_approx())
        .build_parallel()
        .run(|| {
            let baseline = baseline.clone();
            let dirty_count = dirty_count.clone();
            Box::new(move |entry| {
                if let Ok(e) = entry
                    && e.file_type().is_some_and(|ft| ft.is_file())
                    && let Ok(meta) = e.metadata()
                {
                    let mtime_ns = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    let sig = (meta.len(), mtime_ns);
                    let is_dirty = match baseline.get(e.path()) {
                        Some(&prev) => prev != sig,
                        None => true,
                    };
                    if is_dirty {
                        if let Ok(bytes) = std::fs::read(e.path()) {
                            let _ = blake3::hash(&bytes);
                        }
                        dirty_count.fetch_add(1, Ordering::Relaxed);
                    }
                }
                ignore::WalkState::Continue
            })
        });
    let walk_incremental_dirty_ms = t_inc.elapsed().as_secs_f64() * 1000.0;
    let walk_incremental_dirty_detected = dirty_count.load(Ordering::Relaxed);

    // 1. Benchmark ignore::WalkParallel discovery
    let t_walk = Instant::now();
    let count = Arc::new(AtomicUsize::new(0));
    WalkBuilder::new(root)
        .threads(num_cpus_approx())
        .build_parallel()
        .run(|| {
            let count = count.clone();
            Box::new(move |entry| {
                if let Ok(e) = entry
                    && e.file_type().is_some_and(|ft| ft.is_file())
                {
                    count.fetch_add(1, Ordering::Relaxed);
                }
                ignore::WalkState::Continue
            })
        });
    let walk_ms = t_walk.elapsed().as_secs_f64() * 1000.0;

    // 2. Benchmark ignore::WalkParallel + BLAKE3 full-tree hash
    let t_hash = Instant::now();
    let hashed = Arc::new(AtomicUsize::new(0));
    WalkBuilder::new(root)
        .threads(num_cpus_approx())
        .build_parallel()
        .run(|| {
            let hashed = hashed.clone();
            Box::new(move |entry| {
                if let Ok(e) = entry
                    && e.file_type().is_some_and(|ft| ft.is_file())
                    && let Ok(bytes) = std::fs::read(e.path())
                {
                    let _ = blake3::hash(&bytes);
                    hashed.fetch_add(1, Ordering::Relaxed);
                }
                ignore::WalkState::Continue
            })
        });
    let walk_blake3_ms = t_hash.elapsed().as_secs_f64() * 1000.0;

    // 3. Benchmark git status --porcelain=v2 -z
    let t_git = Instant::now();
    let out = Command::new("git")
        .args(["status", "--porcelain=v2", "-z"])
        .current_dir(root)
        .output()?;
    let git_status_ms = t_git.elapsed().as_secs_f64() * 1000.0;
    if !out.status.success() {
        bail!("git status --porcelain=v2 -z failed");
    }
    let changed_detected = out
        .stdout
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .count();

    if changed_detected != 30 {
        bail!("expected 30 changed/untracked entries in git status, got {changed_detected}");
    }

    Ok((
        total_files,
        walk_incremental_dirty_ms,
        walk_incremental_dirty_detected,
        walk_ms,
        walk_blake3_ms,
        git_status_ms,
        changed_detected,
    ))
}

fn num_cpus_approx() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8)
}

fn bench_10k_diff_and_syntect() -> Result<(usize, f64, usize, f64, f64, f64, f64, f64, usize, f64)> {
    let diff_lines = 10_000usize;
    let mut before = String::with_capacity(diff_lines * 55);
    let mut after = String::with_capacity(diff_lines * 56);

    for i in 0..diff_lines {
        let base_line = format!(
            "pub fn process_task_event_{i:05}(seq: u64, host: &str) -> usize {{ (seq as usize) ^ host.len() }}\n"
        );
        before.push_str(&base_line);
        if i % 333 == 10 {
            // Scattered modification (~30 hunks, ~90 changed/inserted lines)
            after.push_str(&format!(
                "pub fn process_task_event_{i:05}(seq: u64, host: &str, fast: bool) -> usize {{\n"
            ));
            after.push_str("    let factor = if fast { 2 } else { 1 };\n");
            after.push_str("    ((seq as usize) ^ host.len()) * factor\n}\n");
        } else if i % 500 == 250 {
            // Deletion
        } else {
            after.push_str(&base_line);
        }
    }

    // Pre-load syntect SyntaxSet & ThemeSet (done once at daemon/client startup)
    let t_load = Instant::now();
    let ps = SyntaxSet::load_defaults_newlines();
    let ts = ThemeSet::load_defaults();
    let syntax = ps
        .find_syntax_by_extension("rs")
        .ok_or_else(|| anyhow!("Rust syntax not found"))?;
    let theme = &ts.themes["base16-ocean.dark"];
    let syntect_load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    // One-time Rust grammar warmup (triggers syntect OnceCell lazy_contexts & fancy-regex compilation once at startup)
    let t_warm = Instant::now();
    let mut warm_hl = HighlightLines::new(syntax, theme);
    for sample in [
        "pub fn warm(seq: u64, host: &str, fast: bool) -> Result<usize, ()> {\n",
        "    let factor = if fast { 2 } else { 1 };\n",
        "    let s = \"ok\"; // comment\n",
        "    Ok(((seq as usize) ^ host.len()) * factor + s.len())\n",
        "}\n",
    ] {
        let _ = warm_hl.highlight_line(sample, &ps)?;
    }
    let syntect_grammar_warmup_ms = t_warm.elapsed().as_secs_f64() * 1000.0;

    // 1. Benchmark imara-diff Histogram + postprocess + unified_diff on 10,000 lines
    let t_diff = Instant::now();
    let input = InternedInput::new(before.as_str(), after.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let hunks = diff.hunks().count();
    let unified = diff
        .unified_diff(
            &BasicLineDiffPrinter(&input.interner),
            UnifiedDiffConfig::default(),
            &input,
        )
        .to_string();
    let imara_diff_ms = t_diff.elapsed().as_secs_f64() * 1000.0;

    // 2. Stage-1 First Paint: highlight visible 80-line virtual viewport
    let t_vp = Instant::now();
    let mut hl_vp = HighlightLines::new(syntax, theme);
    let mut vp_spans = 0usize;
    for line in LinesWithEndings::from(&unified).take(80) {
        let code_slice = if line.starts_with('+') || line.starts_with('-') || line.starts_with(' ') {
            &line[1..]
        } else {
            line
        };
        let ranges = hl_vp.highlight_line(code_slice, &ps)?;
        vp_spans += ranges.len();
    }
    let syntect_viewport_80_ms = t_vp.elapsed().as_secs_f64() * 1000.0;
    if vp_spans == 0 {
        bail!("syntect viewport produced 0 spans");
    }

    // 3. Stage-2 Background: highlight ALL unified diff hunk lines (~450 lines)
    let t_hl = Instant::now();
    let mut hl = HighlightLines::new(syntax, theme);
    let mut highlighted_lines = 0usize;
    let mut token_spans = 0usize;
    for line in LinesWithEndings::from(&unified) {
        let code_slice = if line.starts_with('+') || line.starts_with('-') || line.starts_with(' ') {
            &line[1..]
        } else {
            line
        };
        let ranges = hl.highlight_line(code_slice, &ps)?;
        token_spans += ranges.len();
        highlighted_lines += 1;
    }
    let syntect_changed_hunks_ms = t_hl.elapsed().as_secs_f64() * 1000.0;
    if token_spans == 0 {
        bail!("syntect produced 0 spans");
    }

    let first_paint_diff_plus_viewport_ms = imara_diff_ms + syntect_viewport_80_ms;
    let total_ms = imara_diff_ms + syntect_changed_hunks_ms;

    Ok((
        diff_lines,
        imara_diff_ms,
        hunks,
        syntect_load_ms,
        syntect_grammar_warmup_ms,
        syntect_viewport_80_ms,
        first_paint_diff_plus_viewport_ms,
        syntect_changed_hunks_ms,
        highlighted_lines,
        total_ms,
    ))
}

pub fn run() -> Result<Sr0708Report> {
    let (pty_probes, pty_echo_p50_ms, pty_echo_p95_ms, pty_echo_p99_ms) = bench_pty_echo()?;
    let (grandchild_pid, grandchild_survived) = verify_unix_process_group_reaping()?;
    let (
        repo_files,
        walk_incremental_dirty_ms,
        walk_incremental_dirty_detected,
        walk_parallel_ms,
        walk_parallel_blake3_ms,
        git_status_v2_ms,
        git_status_changed_detected,
    ) = bench_50k_git_repo()?;
    let (
        diff_lines,
        imara_diff_ms,
        imara_hunks,
        syntect_load_ms,
        syntect_grammar_warmup_ms,
        syntect_viewport_80_ms,
        first_paint_diff_plus_viewport_ms,
        syntect_changed_hunks_ms,
        syntect_changed_lines,
        total_diff_plus_highlight_ms,
    ) = bench_10k_diff_and_syntect()?;

    Ok(Sr0708Report {
        pty_probes,
        pty_echo_p50_ms,
        pty_echo_p95_ms,
        pty_echo_p99_ms,
        grandchild_pid,
        grandchild_survived,
        repo_files,
        walk_incremental_dirty_ms,
        walk_incremental_dirty_detected,
        walk_parallel_ms,
        walk_parallel_blake3_ms,
        git_status_v2_ms,
        git_status_changed_detected,
        diff_lines,
        imara_diff_ms,
        imara_hunks,
        syntect_load_ms,
        syntect_grammar_warmup_ms,
        syntect_viewport_80_ms,
        first_paint_diff_plus_viewport_ms,
        syntect_changed_hunks_ms,
        syntect_changed_lines,
        total_diff_plus_highlight_ms,
    })
}
