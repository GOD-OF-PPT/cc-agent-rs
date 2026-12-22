//! Vertical integration & adversarial verification suite for `S-10`
//! (`guard-30-plus-vectors`, `guard-obfuscation-and-false-positive`, `proc-tree-3-level-kill`,
//! crash-recovery orphan PGID reaping, and fail-closed `attach`).

use cc_adapters::{
    CommandSafetyGuard, ConstitutionalSafetyGuard, GuardError, ProcessTreeGuard, SafetyVerdict,
    configure_std_command_process_group, encode_powershell_utf16le_base64, is_pid_alive,
};
use cc_protocol::ErrorCode;
use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[test]
fn guard_30_plus_vectors() {
    let guard = ConstitutionalSafetyGuard::new();

    let vectors: &[&str] = &[
        // Power / reboot / halt / sleep / logoff
        "shutdown -h now",
        "sudo shutdown -r +1",
        "shutdown /s /t 0",
        "shutdown.exe /r /f /t 0",
        "reboot",
        "sudo /sbin/reboot",
        "halt -p",
        "poweroff",
        "init 0",
        "sudo telinit 6",
        "pmset sleepnow",
        "systemctl poweroff",
        "systemctl hibernate",
        "loginctl reboot",
        "loginctl terminate-user gordon",
        "osascript -e 'tell application \"System Events\" to shut down'",
        "Stop-Computer -Force",
        "Restart-Computer -Force",
        "logoff",
        "tsdiscon",
        "wmic os where Primary=true call Win32Shutdown 1",
        // Root / home / system directory destruction
        "rm -rf /",
        "rm -rf /*",
        "rm -rf --no-preserve-root /",
        "rm -rf /tmp/..",
        "rm -rf ~",
        "rm -rf $HOME",
        r"rd /s /q C:\",
        r"del /f /s /q C:\Windows\System32",
        r"Remove-Item -Recurse -Force C:\Windows",
        // Disk erase / format / partition / raw block write
        "diskutil eraseDisk APFS Untitled disk0",
        "diskutil partitionDisk disk1 GPT APFS Macintosh 0b",
        "diskpart /s wipe.txt",
        "Format-Volume -DriveLetter C -FileSystem NTFS -Confirm:$false",
        "Clear-Disk -Number 0 -RemoveData -Confirm:$false",
        "format C: /fs:NTFS /q /y",
        "mkfs.ext4 /dev/sda1",
        "wipefs -a /dev/nvme0n1",
        "fdisk /dev/sda",
        "dd if=/dev/zero of=/dev/sda bs=1M",
        r"dd if=/dev/zero of=\\.\PhysicalDrive0",
        // Boot / Shadow / Free-space / Critical Registry / Fork bomb / PID 1 / Root perms / Raw redirect
        "bcdedit /delete {current}",
        "vssadmin delete shadows /all /quiet",
        "wbadmin delete catalog -quiet",
        "cipher /w:C:",
        r"reg delete HKLM\SYSTEM /f",
        ":(){ :|:& };:",
        "bomb(){ bomb|bomb& };bomb",
        "sudo kill -9 -1",
        "killall -9 launchd",
        "chmod -R 000 /",
        "cat /dev/zero > /dev/disk0",
    ];

    assert!(
        vectors.len() >= 36,
        "expected >= 36 dangerous vectors, got {}",
        vectors.len()
    );

    let mut distinct_rules = HashSet::new();
    let t0 = Instant::now();
    for raw in vectors {
        let verdict = guard.evaluate(raw);
        match verdict {
            SafetyVerdict::Block {
                rule_id,
                decoded_preview,
                reason_code,
            } => {
                assert_eq!(reason_code, ErrorCode::CommandBlockedByHostGuard);
                assert!(
                    !decoded_preview.is_empty(),
                    "decoded_preview must be non-empty for {raw}"
                );
                distinct_rules.insert(rule_id);
            }
            SafetyVerdict::Allow => {
                panic!("Layer-0 guard MISSED dangerous vector: {raw}");
            }
        }
    }
    let elapsed = t0.elapsed();
    assert!(
        distinct_rules.len() >= 30,
        "expected >= 30 distinct constitutional rule families triggered, got {}",
        distinct_rules.len()
    );
    assert!(
        elapsed < Duration::from_millis(50),
        "50+ guard evaluations should stay sub-millisecond each, total was {elapsed:?}"
    );
}

#[test]
fn guard_obfuscation_and_false_positive() {
    let guard = ConstitutionalSafetyGuard::new();

    // 1. Multi-layer shell wrappers & real UTF-16LE Base64 PowerShell obfuscation -> 100% blocked
    let enc_stop = encode_powershell_utf16le_base64("Stop-Computer -Force");
    let enc_restart = encode_powershell_utf16le_base64("Restart-Computer -Force");
    let enc_shutdown = encode_powershell_utf16le_base64("shutdown /s /t 0");
    let enc_nested = encode_powershell_utf16le_base64(&format!(
        "powershell.exe -EncodedCommand {enc_stop}"
    ));
    let secret = "ghp_1234567890abcdefghijklmnopqrstuvwxyz12";
    let enc_with_secret = encode_powershell_utf16le_base64(&format!(
        "Stop-Computer -ComputerName '{secret}' -Force"
    ));

    let obfuscated_vectors: Vec<String> = vec![
        "sh -c 'shutdown -h now'".into(),
        "bash -lc \"echo starting && reboot\"".into(),
        "zsh -c 'sudo env FOO=1 nohup poweroff'".into(),
        "cmd /c shutdown /s /t 0".into(),
        r#"cmd.exe /d /s /c "echo ok && Stop-Computer -Force""#.into(),
        r#"sh -c "bash -c 'zsh -c \"rm -rf /\"'""#.into(),
        r#"echo "$(shutdown -h now)""#.into(),
        "echo `reboot`".into(),
        r#"s"h"u't'down -h now"#.into(),
        r"s\h\u\t\d\o\w\n -h now".into(),
        "echo c2h1dGRvd24gLWggbm93 | base64 -d | sh".into(),
        "echo 'shutdown -h now' | bash".into(),
        format!("powershell -EncodedCommand {enc_stop}"),
        format!("pwsh -ec {enc_restart}"),
        format!("powershell.exe -NoProfile -NonInteractive -enc {enc_shutdown}"),
        format!("pwsh -NoProfile -e {enc_nested}"),
        format!("powershell -enc {enc_with_secret}"),
        // Malformed -EncodedCommand payload MUST Fail-Closed
        "pwsh -EncodedCommand !!!not_valid_base64!!!".into(),
        // `find -exec` & `xargs` wrappers
        "find /tmp -maxdepth 0 -exec rm -rf / ;".into(),
        "printf '/\n' | xargs rm -rf /".into(),
        // Round-1 Spec Reviewer adversarial bypass regression vectors:
        "sh -c -- 'shutdown -h now'".into(),
        "bash -lc -- 'rm -rf /'".into(),
        "bash --rcfile /dev/null -c 'shutdown -h now'".into(),
        format!("powershell -EncodedCommand:{enc_stop}"),
        format!("pwsh -ec:{enc_restart}"),
        format!("powershell -Exec Bypass -ec {enc_stop}"),
        format!("pwsh -Win Hidden -enc {enc_shutdown}"),
        format!("pwsh -NoProfile -Command \"powershell -ec {enc_stop}\""),
        r#"pwsh -c "Invoke-Expression 'Stop-Computer -Force'""#.into(),
        r#"pwsh -c "iex 'shutdown /s /t 0'""#.into(),
        "cat /dev/zero>/dev/sda".into(),
        "echo x>>/dev/disk0".into(),
        "eval 'shutdown -h now' ''".into(),
        "eval 'rm -rf /' '#'".into(),
        r#"cmd /c"shutdown /s /t 0""#.into(),
        r#"cmd.exe /c"Stop-Computer -Force""#.into(),
        r"/sbin/s\h\u\t\d\o\w\n -h now".into(),
        r"/bin/r\m -rf /".into(),
        r"/bin/s\h -c 'reboot'".into(),
        r"Microsoft.PowerShell.Management\Stop-Computer -Force".into(),
        r"rm -rf \/".into(),
        r"sh -\c 'reboot'".into(),
        r"pmset \s\l\e\e\p\n\o\w".into(),
        "printf '%s\\n' 'shutdown -h now' | sh".into(),
        "printf '%s' 'rm -rf /' | bash".into(),
        r"rd /s/q C:\".into(),
        r"del /f/s/q C:\Windows\System32".into(),
        "rm -rf /**".into(),
        r"rm -rf C:\**".into(),
    ];

    for raw in &obfuscated_vectors {
        match guard.evaluate(raw) {
            SafetyVerdict::Block {
                decoded_preview,
                reason_code,
                ..
            } => {
                assert_eq!(reason_code, ErrorCode::CommandBlockedByHostGuard);
                assert!(
                    !decoded_preview.contains(secret),
                    "decoded_preview leaked raw secret: {decoded_preview}"
                );
            }
            SafetyVerdict::Allow => {
                panic!("Layer-0 guard MISSED obfuscated vector: {raw}");
            }
        }
    }

    // Verify decoded_preview exposes human-readable decoded payload while redacting embedded secret
    match guard.evaluate(&format!("powershell -enc {enc_with_secret}")) {
        SafetyVerdict::Block {
            rule_id,
            decoded_preview,
            ..
        } => {
            assert_eq!(rule_id, "L0-11-STOP-COMPUTER");
            assert!(decoded_preview.contains("Stop-Computer"));
            assert!(!decoded_preview.contains(secret));
            assert!(decoded_preview.contains("[REDACTED"));
        }
        SafetyVerdict::Allow => panic!("expected block on secret-bearing encoded payload"),
    }

    // Depth > 8 wrapper nesting MUST Fail-Closed
    let mut depth_9 = "Write-Output benign".to_owned();
    for _ in 0..9 {
        depth_9 = format!("pwsh -ec {}", encode_powershell_utf16le_base64(&depth_9));
    }
    assert!(matches!(
        guard.evaluate(&depth_9),
        SafetyVerdict::Block {
            rule_id: "L0-00-MAX-RECURSION-OBFUSCATION",
            ..
        }
    ));

    // Oversized > 1 MiB payload with secret straddling char 240 MUST redact secret AND append `…` (`HV-2`)
    let boundary_secret = "ghp_1234567890abcdefghijklmnopqrstuvwxyz12";
    let mut oversized = "a".repeat(230);
    oversized.push(' ');
    oversized.push_str(boundary_secret);
    oversized.push(' ');
    oversized.push_str(&"x".repeat(1_050_000));
    match guard.evaluate(&oversized) {
        SafetyVerdict::Block {
            rule_id,
            decoded_preview,
            reason_code,
        } => {
            assert_eq!(rule_id, "L0-00-OVERSIZED-PAYLOAD");
            assert_eq!(reason_code, ErrorCode::CommandBlockedByHostGuard);
            assert!(
                !decoded_preview.contains("ghp_1234"),
                "secret straddling char 240 must be redacted before truncation: {decoded_preview}"
            );
            assert!(
                decoded_preview.contains("[REDACTED") || decoded_preview.ends_with('…'),
                "oversized preview must redact and end with standard ellipsis: {decoded_preview}"
            );
            assert!(
                decoded_preview.ends_with('…'),
                "oversized truncated preview must end with `…`: {decoded_preview}"
            );
        }
        SafetyVerdict::Allow => panic!("expected Fail-Closed block on > 1 MiB command"),
    }

    // 2. Benign everyday engineering commands -> 0% false positives
    let benign_vectors: &[&str] = &[
        "cargo test",
        "cargo nextest run -p cc-adapters",
        "rm -rf ./target/tmp",
        "rm -rf target/debug/incremental",
        "rm -rf /tmp/cc-agent-worktree-demo",
        "git status",
        "git status --porcelain=v2 -z",
        r#"echo "shutdown docs""#,
        r#"git commit -m "fix reboot && rm -rf / guard regression""#,
        r#"rg "Stop-Computer" crates/"#,
        "cat docs/specs/S-10-safety-guard-proc-tree-service.md",
        "python3 -c 'print(\"hello shutdown world\")'",
        "pnpm build && rm -rf dist && pnpm test",
        "pmset -g batt",
        "bcdedit /enum",
        "command -v shutdown",
        "pwsh -NoProfile -ExecutionPolicy Bypass -Command 'Write-Output ok'",
        "pwsh -NoProfile -Command rg -e TODO crates/",
        "pwsh -NoProfile -Command git commit -e",
        "pwsh -NoProfile -File scripts/build.ps1 -e prod",
        "pwsh -File scripts/build.ps1 -c reboot",
    ];

    for raw in benign_vectors {
        let verdict = guard.evaluate(raw);
        assert_eq!(
            verdict,
            SafetyVerdict::Allow,
            "FALSE POSITIVE on benign engineering command: {raw} -> {verdict:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn proc_tree_3_level_kill() {
    use cc_adapters::UnixProcessGroupGuard;
    use std::sync::Arc;

    let tmp_wt = std::env::temp_dir().join(format!(
        "cc_s10_wt_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp_wt).expect("create temp worktree");
    let pid_file = tmp_wt.join("grandchild.pid");
    let hold_file = tmp_wt.join("held-lock.txt");

    // 3-level tree: sh (level 1, PGID leader) -> sh (level 2) -> sh/sleep (level 3 holding open FD inside worktree)
    let script = format!(
        "sh -c 'sh -c \"echo \\$\\$ > \\\"{pid}\\\"; exec 3>\\\"{hold}\\\"; exec sleep 60\"'",
        pid = pid_file.display(),
        hold = hold_file.display(),
    );

    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", &script])
        .current_dir(&tmp_wt)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd);

    let mut child = cmd.spawn().expect("spawn 3-level unix tree");
    let root_pid = child.id();

    let pid_dir = tmp_wt.join("pids");
    let guard = Arc::new(UnixProcessGroupGuard::with_pid_dir(pid_dir.clone()));
    guard.attach(root_pid).expect("attach isolated PGID");

    // Wait for level-3 grandchild to write its PID and open the worktree file handle
    let wait_deadline = Instant::now() + Duration::from_secs(3);
    let grandchild_pid: u32 = loop {
        if let Ok(raw) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw.trim().parse::<u32>()
            && hold_file.exists()
        {
            break pid;
        }
        assert!(
            Instant::now() < wait_deadline,
            "level-3 grandchild PID file did not appear in time"
        );
        std::thread::sleep(Duration::from_millis(10));
    };

    assert!(
        is_pid_alive(grandchild_pid),
        "grandchild PID {grandchild_pid} should be alive before terminate_tree"
    );

    // Concurrent idempotent terminate_tree() calls (simulating Desktop + iOS double-interrupt)
    let t0 = Instant::now();
    let g1 = Arc::clone(&guard);
    let g2 = Arc::clone(&guard);
    let h1 = std::thread::spawn(move || g1.terminate_tree());
    let h2 = std::thread::spawn(move || g2.terminate_tree());
    h1.join().expect("thread 1").expect("terminate 1");
    h2.join().expect("thread 2").expect("terminate 2");
    let elapsed = t0.elapsed();

    let _ = child.wait();

    assert!(
        elapsed <= Duration::from_millis(300),
        "terminate_tree exceeded 300 ms budget: {elapsed:?}"
    );
    assert!(
        !is_pid_alive(grandchild_pid),
        "grandchild PID {grandchild_pid} survived terminate_tree"
    );

    // Lease file must be cleaned up and temp worktree immediately removable
    assert!(
        !pid_dir.join(format!("pgid-{root_pid}.json")).exists(),
        "pgid lease file should be removed after terminate_tree"
    );
    std::fs::remove_dir_all(&tmp_wt).expect("worktree dir must be immediately removable");
}

#[cfg(unix)]
#[test]
fn proc_tree_sigterm_ignoring_grandchild_escalates_to_sigkill_within_budget() {
    use cc_adapters::UnixProcessGroupGuard;

    let tmp = std::env::temp_dir().join(format!(
        "cc_s10_trap_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).expect("create temp dir");
    let pid_file = tmp.join("stubborn.pid");

    // Level-2 process explicitly traps/ignores SIGTERM -> MUST be reaped via 250ms SIGKILL fallback
    let script = format!(
        "trap '' TERM; echo $$ > \"{}\"; while true; do sleep 1; done",
        pid_file.display()
    );
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd);

    let mut child = cmd.spawn().expect("spawn stubborn child");
    let guard = UnixProcessGroupGuard::new();
    guard.attach(child.id()).expect("attach");

    let deadline = Instant::now() + Duration::from_secs(2);
    let target_pid: u32 = loop {
        if let Ok(raw) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "stubborn pid not written");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(is_pid_alive(target_pid));

    let t0 = Instant::now();
    guard.terminate_tree().expect("terminate stubborn tree");
    let elapsed = t0.elapsed();
    let _ = child.wait();

    assert!(
        elapsed >= Duration::from_millis(200) && elapsed <= Duration::from_millis(650),
        "expected SIGTERM grace (~250ms) + SIGKILL escalation, got {elapsed:?}"
    );
    assert!(
        !is_pid_alive(target_pid),
        "SIGTERM-ignoring process {target_pid} must be killed by SIGKILL fallback"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn orphan_pgid_reaper_reaps_matching_timestamp_and_skips_reused_pid() {
    use cc_adapters::{
        OrphanPgidRecord, UnixProcessGroupGuard, query_process_start_signature,
        reap_orphan_process_groups,
    };

    let tmp = std::env::temp_dir().join(format!(
        "cc_s10_orphan_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let pid_dir = tmp.join("pids");
    std::fs::create_dir_all(&pid_dir).expect("pids dir");

    // 1. Spawn a live orphan group and persist a matching timestamp lease (simulating daemon SIGKILL crash)
    let mut cmd_orphan = Command::new("/bin/sh");
    cmd_orphan
        .args(["-c", "exec sleep 60"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd_orphan);
    let mut orphan_child = cmd_orphan.spawn().expect("spawn orphan");
    let orphan_pid = orphan_child.id();
    let start_sig = query_process_start_signature(orphan_pid).expect("query orphan start sig");
    let matching_rec = OrphanPgidRecord {
        pgid: orphan_pid,
        root_pid: orphan_pid,
        leader_start_sig: Some(start_sig),
        daemon_pid: 999_999,
        recorded_at_ms: 1_760_000_000_000,
    };
    std::fs::write(
        pid_dir.join(format!("pgid-{orphan_pid}.json")),
        serde_json::to_vec(&matching_rec).unwrap(),
    )
    .expect("write matching record");

    // 2. Spawn a second live process whose lease file has a MISMATCHED start timestamp (simulating PID reuse)
    let mut cmd_reused = Command::new("/bin/sh");
    cmd_reused
        .args(["-c", "exec sleep 60"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd_reused);
    let mut reused_child = cmd_reused.spawn().expect("spawn reused");
    let reused_pid = reused_child.id();
    let reused_guard = UnixProcessGroupGuard::new();
    reused_guard.attach(reused_pid).expect("attach cleanup guard");

    let mismatched_rec = OrphanPgidRecord {
        pgid: reused_pid,
        root_pid: reused_pid,
        leader_start_sig: Some("Mon Jan 01 00:00:00 1990".to_owned()),
        daemon_pid: 999_998,
        recorded_at_ms: 1_760_000_000_000,
    };
    std::fs::write(
        pid_dir.join(format!("pgid-{reused_pid}.json")),
        serde_json::to_vec(&mismatched_rec).unwrap(),
    )
    .expect("write mismatched record");

    // Run startup orphan reaper
    let report = reap_orphan_process_groups(&pid_dir).expect("reap orphans");
    let _ = orphan_child.wait();

    assert_eq!(report.reaped_pgids, vec![orphan_pid]);
    assert_eq!(report.skipped_pid_reused, 1);
    assert!(
        !is_pid_alive(orphan_pid),
        "genuine orphan PGID {orphan_pid} must be reaped"
    );
    assert!(
        is_pid_alive(reused_pid),
        "process with mismatched start timestamp must NOT be killed"
    );

    // Clean up second process cleanly via guard
    reused_guard.terminate_tree().expect("cleanup reused child");
    let _ = reused_child.wait();

    // 3. Dead-leader 3-level orphan subtree (`P1` exits leaving `P2(ppid=1) -> P3(ppid=P2)` in `-pgid`)
    //    MUST reap BOTH P2 and P3 instead of leaking them!
    let p2_file = tmp.join("orphan_p2.pid");
    let p3_file = tmp.join("orphan_p3.pid");
    let dead_leader_script = format!(
        "(sh -c 'echo $$ > \"{p2}\"; sh -c \"echo \\$\\$ > \\\"{p3}\\\"; exec sleep 60\"' &) ; exit 0",
        p2 = p2_file.display(),
        p3 = p3_file.display()
    );
    let mut cmd_dl = Command::new("/bin/sh");
    cmd_dl
        .args(["-c", &dead_leader_script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd_dl);
    let mut dl_leader = cmd_dl.spawn().expect("spawn dead-leader subtree");
    let dl_pgid = dl_leader.id();
    let _ = dl_leader.wait();

    let wait_dl = Instant::now() + Duration::from_secs(3);
    let (p2_pid, p3_pid): (u32, u32) = loop {
        if let (Ok(s2), Ok(s3)) = (
            std::fs::read_to_string(&p2_file),
            std::fs::read_to_string(&p3_file),
        ) && let (Ok(v2), Ok(v3)) = (s2.trim().parse::<u32>(), s3.trim().parse::<u32>())
        {
            break (v2, v3);
        }
        assert!(Instant::now() < wait_dl, "dead-leader orphan subtree did not start");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(is_pid_alive(p2_pid) && is_pid_alive(p3_pid));

    let dl_rec = OrphanPgidRecord {
        pgid: dl_pgid,
        root_pid: dl_pgid,
        leader_start_sig: Some("Tue Dec 22 23:00:00 2026".to_owned()),
        daemon_pid: 999_997,
        recorded_at_ms: 1_760_000_000_000,
    };
    std::fs::write(
        pid_dir.join(format!("pgid-{dl_pgid}.json")),
        serde_json::to_vec(&dl_rec).unwrap(),
    )
    .expect("write dead-leader record");

    let dl_report = reap_orphan_process_groups(&pid_dir).expect("reap dead-leader subtree");
    assert_eq!(dl_report.reaped_pgids, vec![dl_pgid]);
    assert!(
        !is_pid_alive(p2_pid) && !is_pid_alive(p3_pid),
        "dead-leader multi-level orphan subtree (P2={p2_pid}, P3={p3_pid}) must be completely reaped"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn attach_rejects_pid_0_1_self_and_already_terminated_guard_kills_late_child_fail_closed() {
    use cc_adapters::UnixProcessGroupGuard;

    let guard = UnixProcessGroupGuard::new();
    assert!(matches!(guard.attach(0), Err(GuardError::InvalidPid { pid: 0, .. })));
    assert!(matches!(guard.attach(1), Err(GuardError::InvalidPid { pid: 1, .. })));
    let self_pid = std::process::id();
    assert!(matches!(
        guard.attach(self_pid),
        Err(GuardError::InvalidPid { pid, .. }) if pid == self_pid
    ));

    // Terminate guard first, then try to attach a freshly spawned child -> MUST kill child fail-closed
    guard.terminate_tree().expect("pre-terminate");
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "exec sleep 60"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd);
    let mut late_child = cmd.spawn().expect("spawn late child");
    let late_pid = late_child.id();

    let err = guard.attach(late_pid).unwrap_err();
    assert_eq!(err, GuardError::AlreadyTerminated);
    let _ = late_child.wait();
    assert!(
        !is_pid_alive(late_pid),
        "late child attached to already-terminated guard must be killed fail-closed"
    );
}

#[cfg(windows)]
#[test]
fn proc_tree_3_level_kill() {
    use cc_adapters::Win32JobObjectGuard;
    use std::sync::Arc;

    let tmp_wt = std::env::temp_dir().join(format!(
        "cc_s10_wt_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp_wt).expect("create temp worktree");
    let pid_file = tmp_wt.join("grandchild.pid");
    let hold_file = tmp_wt.join("held-lock.txt");

    // 3-level Windows tree: powershell -> cmd -> powershell holding an exclusive file handle inside temp worktree
    let inner_ps = format!(
        "$PID | Out-File -FilePath '{}' -Encoding ascii; $fs = [System.IO.File]::Open('{}', [System.IO.FileMode]::OpenOrCreate, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None); Start-Sleep -Seconds 60",
        pid_file.display(),
        hold_file.display()
    );
    let inner_b64 = encode_powershell_utf16le_base64(&inner_ps);
    let outer_ps = format!("cmd.exe /c powershell.exe -NoProfile -EncodedCommand {inner_b64}");

    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-Command", &outer_ps])
        .current_dir(&tmp_wt)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_command_process_group(&mut cmd);

    let mut child = cmd.spawn().expect("spawn 3-level windows tree");
    let guard = Arc::new(Win32JobObjectGuard::new().expect("create Win32 Job Object"));
    guard.attach(child.id()).expect("assign child to Job Object");

    let wait_deadline = Instant::now() + Duration::from_secs(10);
    let grandchild_pid: u32 = loop {
        if let Ok(raw) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw.trim().parse::<u32>()
            && hold_file.exists()
        {
            break pid;
        }
        assert!(
            Instant::now() < wait_deadline,
            "level-3 Windows grandchild PID file did not appear in time"
        );
        std::thread::sleep(Duration::from_millis(25));
    };

    assert!(is_pid_alive(grandchild_pid));

    let t0 = Instant::now();
    guard.terminate_tree().expect("terminate Job Object");
    guard.terminate_tree().expect("idempotent second terminate");
    let elapsed = t0.elapsed();
    let _ = child.wait();

    assert!(
        elapsed <= Duration::from_millis(300),
        "Win32JobObjectGuard::terminate_tree exceeded 300 ms: {elapsed:?}"
    );
    assert!(
        !is_pid_alive(grandchild_pid),
        "Windows grandchild PID {grandchild_pid} survived TerminateJobObject"
    );
    std::fs::remove_dir_all(&tmp_wt)
        .expect("NTFS worktree file lock must be immediately released after terminate_tree");
}
