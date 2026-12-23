use cc_db::{ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore};
use cc_engine::{
    ProjectCommandOutcome, ProjectManager, ProjectManagerConfig, normalize_repo_path,
    simplify_verbatim_and_drive_path, validate_clone_repo_url,
};
use cc_protocol::{ClientCommand, ClientCommandEnvelope, DomainEvent, ErrorCode};
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc_s08_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_cmd(host_id: &str, client: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = StdCommand::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn s08_windows_unc_drive_casing_and_url_injection_guards() {
    // 1. Windows verbatim UNC & drive casing normalization (`D2-08`)
    assert_eq!(
        simplify_verbatim_and_drive_path(r"\\?\c:\Users\Gordon\Repos\cc-agent-rs\"),
        r"C:\Users\Gordon\Repos\cc-agent-rs"
    );
    assert_eq!(
        simplify_verbatim_and_drive_path("C:/Users/Gordon/Repos/cc-agent-rs/"),
        r"C:\Users\Gordon\Repos\cc-agent-rs"
    );
    assert_eq!(
        simplify_verbatim_and_drive_path(r"\\?\UNC\nas-01\team\cc-agent-rs\"),
        r"\\nas-01\team\cc-agent-rs"
    );
    assert_eq!(
        normalize_repo_path(r"\\?\c:\Users\Gordon\Repo\", None, Some("h1")).expect("win norm"),
        r"C:\Users\Gordon\Repo"
    );

    // 2. Git URL scheme & option-injection rejection (`S-08` §6.2)
    for bad in [
        "--upload-pack=/tmp/evil.sh",
        "-oProxyCommand=sh",
        "file:///etc/passwd",
        "http://insecure.example.com/org/repo.git",
        "git://github.com/org/repo.git",
        "ext::sh -c evil",
        "https://github.com/org/repo.git --depth=1",
        "",
    ] {
        let err = validate_clone_repo_url(bad, false, Some("h1")).unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::ProjectCloneInvalidUrl,
            "expected PROJECT_CLONE_INVALID_URL for {bad:?}"
        );
    }

    for good in [
        "https://github.com/GOD-OF-PPT/cc-agent-rs.git",
        "ssh://git@github.com/GOD-OF-PPT/cc-agent-rs.git",
        "git@github.com:GOD-OF-PPT/cc-agent-rs.git",
    ] {
        assert!(
            validate_clone_repo_url(good, false, Some("h1")).is_ok(),
            "expected valid URL: {good}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn s08_symlink_dedup_non_git_init_and_concurrent_registration_race() {
    let tmp = make_temp_dir("reg");
    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-s08").expect("host store"));
    let mgr = ProjectManager::new(
        "host-mac-s08",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), tmp.join("clones")),
    );

    // 1. Non-Git folder -> preflight reports exists=true, is_git_repo=false
    let plain_dir = tmp.join("plain-workspace");
    std::fs::create_dir_all(&plain_dir).expect("plain dir");

    let pre = mgr
        .preflight_project_path(&plain_dir.to_string_lossy())
        .await
        .expect("preflight plain");
    assert!(pre.exists);
    assert!(!pre.is_git_repo);
    assert!(pre.existing_project_id.is_none());
    assert_eq!(pre.suggested_name.as_deref(), Some("plain-workspace"));

    // Register without `init_if_missing` -> structured PROJECT_PATH_NOT_GIT_REPO
    let not_git_err = mgr
        .handle_command(
            make_cmd(
                "host-mac-s08",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: plain_dir.to_string_lossy().into_owned(),
                    name: None,
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_760_000_000_010,
        )
        .await
        .unwrap_err();
    assert_eq!(not_git_err.code, ErrorCode::ProjectPathNotGitRepo);

    // Register WITH `init_if_missing: true` -> runs real `git init` and registers cleanly!
    let reg_res = mgr
        .handle_command(
            make_cmd(
                "host-mac-s08",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: plain_dir.to_string_lossy().into_owned(),
                    name: Some("Plain Init Repo".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: true,
                },
            ),
            1_760_000_000_020,
        )
        .await
        .expect("init and register succeeds");

    let registered_id = match reg_res {
        ProjectCommandOutcome::ProjectRegistered { project, .. } => {
            assert_eq!(project.name, "Plain Init Repo");
            assert_eq!(project.default_branch, "main");
            assert!(plain_dir.join(".git").exists());
            project.project_id
        }
        other => panic!("expected ProjectRegistered, got {other:?}"),
    };

    // 2. Unix symlink pointing to the exact same directory MUST dedup with PROJECT_PATH_ALREADY_EXISTS
    let sym_link = tmp.join("plain-symlink");
    std::os::unix::fs::symlink(&plain_dir, &sym_link).expect("create symlink");

    let pre_sym = mgr
        .preflight_project_path(&sym_link.to_string_lossy())
        .await
        .expect("preflight symlink");
    assert!(pre_sym.is_git_repo);
    assert_eq!(
        pre_sym.existing_project_id.as_deref(),
        Some(registered_id.as_str())
    );

    let dup_err = mgr
        .handle_command(
            make_cmd(
                "host-mac-s08",
                "client-ios",
                ClientCommand::RegisterProject {
                    repo_path: sym_link.to_string_lossy().into_owned(),
                    name: None,
                    default_branch: None,
                    init_if_missing: false,
                },
            ),
            1_760_000_000_030,
        )
        .await
        .unwrap_err();
    assert_eq!(dup_err.code, ErrorCode::ProjectPathAlreadyExists);

    // 3. Concurrent registration race from Desktop + iPhone on a brand-new git repo -> 1 winner, 1 ALREADY_EXISTS
    let race_dir = tmp.join("race-repo");
    std::fs::create_dir_all(&race_dir).expect("race dir");
    run_git(&race_dir, &["init", "-b", "main"]);

    let (r1, r2) = tokio::join!(
        mgr.handle_command(
            make_cmd(
                "host-mac-s08",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: race_dir.to_string_lossy().into_owned(),
                    name: None,
                    default_branch: None,
                    init_if_missing: false,
                },
            ),
            1_760_000_000_040,
        ),
        mgr.handle_command(
            make_cmd(
                "host-mac-s08",
                "client-ios",
                ClientCommand::RegisterProject {
                    repo_path: race_dir.to_string_lossy().into_owned(),
                    name: None,
                    default_branch: None,
                    init_if_missing: false,
                },
            ),
            1_760_000_000_041,
        ),
    );
    let ok_count = usize::from(r1.is_ok()) + usize::from(r2.is_ok());
    assert_eq!(ok_count, 1, "exactly one concurrent registrant must win");
    let loser_err = r1.err().or_else(|| r2.err()).expect("one loser");
    assert_eq!(loser_err.code, ErrorCode::ProjectPathAlreadyExists);
    assert_eq!(mgr.list_projects().await.expect("list").len(), 2);

    drop(mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s08_real_bare_repo_streaming_clone_replicates_to_client_replica() {
    let tmp = make_temp_dir("clone_bare");
    let seed_repo = tmp.join("seed-src");
    let bare_repo = tmp.join("origin-bare.git");
    std::fs::create_dir_all(&seed_repo).expect("seed dir");

    run_git(&seed_repo, &["init", "-b", "main"]);
    run_git(&seed_repo, &["config", "user.email", "test@cc-agent.local"]);
    run_git(&seed_repo, &["config", "user.name", "CC Agent Test"]);
    std::fs::write(seed_repo.join("README.md"), "# CC-AGENT-RS S-08 Test\n").expect("readme");
    run_git(&seed_repo, &["add", "README.md"]);
    run_git(&seed_repo, &["commit", "-m", "initial commit"]);
    run_git(
        &tmp,
        &[
            "clone",
            "--bare",
            &seed_repo.to_string_lossy(),
            &bare_repo.to_string_lossy(),
        ],
    );

    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-clone").expect("host store"));
    let clone_root = tmp.join("managed-clones");
    let mgr = ProjectManager::new(
        "host-mac-clone",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), clone_root.clone()),
    );
    let mut rx = mgr.subscribe();

    let started = mgr
        .handle_command(
            make_cmd(
                "host-mac-clone",
                "client-ios",
                ClientCommand::CloneProject {
                    repo_url: bare_repo.to_string_lossy().into_owned(),
                    target_dir_name: Some("cloned-app".into()),
                },
            ),
            1_760_000_000_100,
        )
        .await
        .expect("clone starts");

    let job_id = match started {
        ProjectCommandOutcome::CloneStarted { clone_job_id, .. } => clone_job_id,
        other => panic!("expected CloneStarted, got {other:?}"),
    };

    // Wait for terminal 100% progress event with finished_project_id
    let mut finished_project_id = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
            && let DomainEvent::ProjectCloneProgress {
                clone_job_id,
                percent,
                finished_project_id: pid,
                error,
                ..
            } = env.event
            && clone_job_id == job_id
        {
            assert!(error.is_none(), "unexpected clone error: {error:?}");
            if percent == Some(100) && pid.is_some() {
                finished_project_id = pid;
                break;
            }
        }
    }
    let finished_pid = finished_project_id.expect("clone must reach 100% and register project");
    assert!(clone_root.join("cloned-app").join("README.md").exists());

    let host_projects = mgr.list_projects().await.expect("list projects");
    assert_eq!(host_projects.len(), 1);
    assert_eq!(host_projects[0].project_id, finished_pid);
    assert_eq!(host_projects[0].name, "cloned-app");
    assert_eq!(host_projects[0].default_branch, "main");

    // Verify simultaneous CloneProject race targeting the same target_dir_name (`S-08` §4.2):
    // exactly 1 wins with CloneStarted and 1 loses with PROJECT_PATH_ALREADY_EXISTS without
    // wiping the winning clone directory.
    let (c1, c2) = tokio::join!(
        mgr.handle_command(
            make_cmd(
                "host-mac-clone",
                "client-desktop",
                ClientCommand::CloneProject {
                    repo_url: bare_repo.to_string_lossy().into_owned(),
                    target_dir_name: Some("race-clone-app".into()),
                },
            ),
            1_760_000_000_110,
        ),
        mgr.handle_command(
            make_cmd(
                "host-mac-clone",
                "client-ios",
                ClientCommand::CloneProject {
                    repo_url: bare_repo.to_string_lossy().into_owned(),
                    target_dir_name: Some("race-clone-app".into()),
                },
            ),
            1_760_000_000_111,
        ),
    );
    let clone_ok_count = usize::from(c1.is_ok()) + usize::from(c2.is_ok());
    assert_eq!(clone_ok_count, 1, "exactly one concurrent clone must win");
    let clone_loser_err = c1.as_ref().err().or_else(|| c2.as_ref().err()).expect("one loser");
    assert_eq!(clone_loser_err.code, ErrorCode::ProjectPathAlreadyExists);
    let race_job_id = match c1.ok().or_else(|| c2.ok()).expect("one winner") {
        ProjectCommandOutcome::CloneStarted { clone_job_id, .. } => clone_job_id,
        other => panic!("expected CloneStarted, got {other:?}"),
    };
    let mut race_finished = false;
    let race_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < race_deadline {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
            && let DomainEvent::ProjectCloneProgress {
                clone_job_id,
                percent,
                finished_project_id,
                error,
                ..
            } = env.event
            && clone_job_id == race_job_id
        {
            assert!(error.is_none(), "winning clone must not fail: {error:?}");
            if percent == Some(100) && finished_project_id.is_some() {
                race_finished = true;
                break;
            }
        }
    }
    assert!(race_finished, "winning concurrent clone must complete");
    assert!(clone_root.join("race-clone-app").join("README.md").exists());

    // Verify Desktop ClientReplicaStore projection syncs ProjectRegistered losslessly (zero migration)
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica store");
    let replayed = store.replay_since(0, 100).await.expect("replay");
    replica
        .apply_replica_batch("host-mac-clone", replayed)
        .await
        .expect("apply replica");
    let replica_projects = replica
        .list_projects("host-mac-clone")
        .await
        .expect("replica list projects");
    assert_eq!(replica_projects.len(), 2);
    assert!(replica_projects.iter().any(|p| p.project_id == finished_pid && p.name == "cloned-app"));
    assert!(replica_projects.iter().any(|p| p.name == "race-clone-app"));

    drop(mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn s08_clone_cancel_leaves_zero_residue_and_auth_failure_does_not_hang() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = make_temp_dir("clone_cancel_auth");
    let fake_bin = tmp.join("bin");
    std::fs::create_dir_all(&fake_bin).expect("bin");

    // 1. Slow fake git that writes partial files into target dir and streams progress before sleeping
    let slow_git = fake_bin.join("git-slow");
    std::fs::write(
        &slow_git,
        "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nTARGET=\"$5\"\nmkdir -p \"$TARGET/.git\"\necho 'partial' > \"$TARGET/partial.tmp\"\necho 'Receiving objects:  35% (35/100)' >&2\nexec sleep 10\n",
    )
    .expect("write slow git");
    let mut perms = std::fs::metadata(&slow_git).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&slow_git, perms).unwrap();
    let _ = StdCommand::new(&slow_git).arg("--warmup").output();

    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-cancel").expect("host store"));
    let clone_root = tmp.join("clones");
    let mgr = ProjectManager::new(
        "host-mac-cancel",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), clone_root.clone())
            .with_git_bin(slow_git),
    );
    let mut rx = mgr.subscribe();

    let started = mgr
        .handle_command(
            make_cmd(
                "host-mac-cancel",
                "client-desktop",
                ClientCommand::CloneProject {
                    repo_url: "https://github.com/example/slow-repo.git".into(),
                    target_dir_name: Some("slow-repo".into()),
                },
            ),
            1_760_000_000_200,
        )
        .await
        .expect("clone starts");

    let job_id = match started {
        ProjectCommandOutcome::CloneStarted { clone_job_id, .. } => clone_job_id,
        other => panic!("expected CloneStarted, got {other:?}"),
    };

    // Wait until 35% progress arrives so partial files definitely exist on disk
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
            && let DomainEvent::ProjectCloneProgress {
                percent: Some(35), ..
            } = env.event
        {
            break;
        }
    }
    assert!(
        clone_root.join("slow-repo").join("partial.tmp").exists(),
        "partial file must exist before cancel"
    );

    let cancel_out = mgr
        .handle_command(
            make_cmd(
                "host-mac-cancel",
                "client-desktop",
                ClientCommand::CancelCloneProject {
                    clone_job_id: job_id,
                },
            ),
            1_760_000_000_250,
        )
        .await
        .expect("cancel clone");
    assert!(matches!(
        cancel_out,
        ProjectCommandOutcome::CloneCancelled {
            cleaned_up: true,
            ..
        }
    ));
    assert!(
        !clone_root.join("slow-repo").exists(),
        "cancelled clone MUST leave 0 residual files/dirs on disk"
    );

    // 2. Auth-failing fake git verifies `GIT_TERMINAL_PROMPT=0` prevents hang & classifies `GIT_AUTH_FAILED`
    let auth_git = fake_bin.join("git-auth-fail");
    std::fs::write(
        &auth_git,
        "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nif [ \"$GIT_TERMINAL_PROMPT\" != \"0\" ]; then echo 'missing GIT_TERMINAL_PROMPT=0' >&2; exit 2; fi\nTARGET=\"$5\"\nmkdir -p \"$TARGET\"\necho 'fatal: could not read Username for '\''https://github.com'\'': terminal prompts disabled' >&2\nexit 128\n",
    )
    .expect("write auth git");
    let mut perms2 = std::fs::metadata(&auth_git).unwrap().permissions();
    perms2.set_mode(0o755);
    std::fs::set_permissions(&auth_git, perms2).unwrap();
    let _ = StdCommand::new(&auth_git).arg("--warmup").output();

    let auth_mgr = ProjectManager::new(
        "host-mac-cancel",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), clone_root.clone())
            .with_git_bin(auth_git),
    );
    let mut auth_rx = auth_mgr.subscribe();
    let auth_started = auth_mgr
        .handle_command(
            make_cmd(
                "host-mac-cancel",
                "client-ios",
                ClientCommand::CloneProject {
                    repo_url: "https://user:ghp_1234567890abcdefghijklmnopqrstuvwxyz12@github.com/private/repo.git".into(),
                    target_dir_name: Some("private-repo".into()),
                },
            ),
            1_760_000_000_300,
        )
        .await
        .expect("auth clone starts");
    let auth_job_id = match auth_started {
        ProjectCommandOutcome::CloneStarted { clone_job_id, .. } => clone_job_id,
        other => panic!("expected CloneStarted, got {other:?}"),
    };

    let mut saw_auth_err = false;
    let deadline2 = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline2 {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(500), auth_rx.recv()).await
            && let DomainEvent::ProjectCloneProgress {
                clone_job_id,
                repo_url,
                error: Some(err),
                ..
            } = env.event
            && clone_job_id == auth_job_id
        {
            assert_eq!(err.code, ErrorCode::GitAuthFailed);
            assert!(
                !repo_url.contains("ghp_1234567890"),
                "embedded PAT MUST be redacted in ProjectCloneProgress.repo_url: {repo_url}"
            );
            saw_auth_err = true;
            break;
        }
    }
    assert!(saw_auth_err, "expected GIT_AUTH_FAILED event");
    assert!(
        !clone_root.join("private-repo").exists(),
        "failed clone MUST clean up partial directory"
    );

    drop(auth_mgr);
    drop(mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s08_project_settings_atomic_concurrent_merge_layer0_guard_and_redaction() {
    let tmp = make_temp_dir("proj_settings");
    let repo_dir = tmp.join("settings-repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    run_git(&repo_dir, &["init", "-b", "main"]);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-pset").expect("host store"));
    let mgr = ProjectManager::new(
        "host-mac-pset",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), tmp.join("clones")),
    );

    let reg = mgr
        .handle_command(
            make_cmd(
                "host-mac-pset",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("Settings Repo".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_760_000_000_400,
        )
        .await
        .expect("register");
    let project_id = match reg {
        ProjectCommandOutcome::ProjectRegistered { project, .. } => project.project_id,
        other => panic!("expected ProjectRegistered, got {other:?}"),
    };

    // 1. Layer-0 guard MUST block dangerous commands in `safe_commands` and `deploy_command`
    for dangerous in [
        "rm -rf /",
        "shutdown -h now",
        "mkfs.ext4 /dev/sda1",
        "dd if=/dev/zero of=/dev/disk0",
    ] {
        let err = mgr
            .handle_command(
                make_cmd(
                    "host-mac-pset",
                    "client-desktop",
                    ClientCommand::UpdateProjectSettings {
                        project_id: project_id.clone(),
                        default_branch: None,
                        safe_commands: Some(vec![dangerous.into()]),
                        deploy_command: None,
                        max_concurrent: None,
                        fallback_chain: None,
                    },
                ),
                1_760_000_000_410,
            )
            .await
            .unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::CommandBlockedByHostGuard,
            "expected Layer-0 block for {dangerous}"
        );
    }

    // 2. Out-of-range `max_concurrent` (0 / 17) & chained shell safe_commands rejected
    for bad_conc in [0u32, 17u32] {
        let err = mgr
            .handle_command(
                make_cmd(
                    "host-mac-pset",
                    "client-desktop",
                    ClientCommand::UpdateProjectSettings {
                        project_id: project_id.clone(),
                        default_branch: None,
                        safe_commands: None,
                        deploy_command: None,
                        max_concurrent: Some(bad_conc),
                        fallback_chain: None,
                    },
                ),
                1_760_000_000_420,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    let chain_err = mgr
        .handle_command(
            make_cmd(
                "host-mac-pset",
                "client-desktop",
                ClientCommand::UpdateProjectSettings {
                    project_id: project_id.clone(),
                    default_branch: None,
                    safe_commands: Some(vec!["cargo test && rm -rf target".into()]),
                    deploy_command: None,
                    max_concurrent: None,
                    fallback_chain: None,
                },
            ),
            1_760_000_000_421,
        )
        .await
        .unwrap_err();
    assert_eq!(chain_err.code, ErrorCode::InvalidProjectConfig);

    // Layer-0 quoted & chained shell bypass attempts must be blocked on both safe_commands and deploy_command
    for bypass in [
        r#"sh -c "rm -rf /""#,
        "bash -lc 'shutdown -h now'",
        r#"rm -rf "/""#,
        "pnpm build;shutdown -h now",
    ] {
        let err = mgr
            .handle_command(
                make_cmd(
                    "host-mac-pset",
                    "client-desktop",
                    ClientCommand::UpdateProjectSettings {
                        project_id: project_id.clone(),
                        default_branch: None,
                        safe_commands: None,
                        deploy_command: Some(Some(bypass.to_owned())),
                        max_concurrent: None,
                        fallback_chain: None,
                    },
                ),
                1_760_000_000_422,
            )
            .await
            .unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::CommandBlockedByHostGuard,
            "bypass must be blocked: {bypass}"
        );
    }

    // Legitimate deploy command with non-root cleanup passes cleanly
    assert!(
        cc_engine::project_manager::validate_deploy_command(
            "pnpm build && rm -rf dist && pnpm deploy",
            Some("host-mac-pset")
        )
        .is_ok()
    );
    // GitHub slug extraction strips ?query and #fragment even without `.git` suffix
    assert_eq!(
        cc_engine::project_manager::extract_github_repo_slug(
            "https://github.com/GOD-OF-PPT/cc-agent-rs?tab=readme#top"
        ),
        Some("GOD-OF-PPT/cc-agent-rs".to_owned())
    );

    // 3. Concurrent disjoint `UpdateProjectSettings` MUST both survive inside single-writer Actor
    let (res_a, res_b) = tokio::join!(
        mgr.handle_command(
            make_cmd(
                "host-mac-pset",
                "client-desktop",
                ClientCommand::UpdateProjectSettings {
                    project_id: project_id.clone(),
                    default_branch: Some("develop".into()),
                    safe_commands: Some(vec!["cargo test".into(), "pnpm lint".into()]),
                    deploy_command: None,
                    max_concurrent: None,
                    fallback_chain: None,
                },
            ),
            1_760_000_000_430,
        ),
        mgr.handle_command(
            make_cmd(
                "host-mac-pset",
                "client-ios",
                ClientCommand::UpdateProjectSettings {
                    project_id: project_id.clone(),
                    default_branch: None,
                    safe_commands: None,
                    deploy_command: Some(Some(
                        "pnpm deploy --token sk-ant-api03-SecretDeployToken999999".into()
                    )),
                    max_concurrent: Some(6),
                    fallback_chain: None,
                },
            ),
            1_760_000_000_431,
        ),
    );
    res_a.expect("patch A succeeds");
    res_b.expect("patch B succeeds");

    let merged = store
        .get_project(&project_id)
        .await
        .expect("get_project")
        .expect("project exists");
    assert_eq!(merged.default_branch, "develop");
    assert_eq!(
        merged.safe_commands,
        vec!["cargo test".to_owned(), "pnpm lint".to_owned()]
    );
    assert_eq!(merged.max_concurrent, 6);
    let deploy_str = merged.deploy_command.as_deref().unwrap_or("");
    assert!(deploy_str.contains("[REDACTED]"));
    assert!(!deploy_str.contains("SecretDeployToken999999"));

    // 4. Explicit `deploy_command: Some(None)` clears deploy command cleanly
    mgr.handle_command(
        make_cmd(
            "host-mac-pset",
            "client-desktop",
            ClientCommand::UpdateProjectSettings {
                project_id: project_id.clone(),
                default_branch: None,
                safe_commands: None,
                deploy_command: Some(None),
                max_concurrent: None,
                fallback_chain: None,
            },
        ),
        1_760_000_000_440,
    )
    .await
    .expect("clear deploy command");
    let after_clear = store.get_project(&project_id).await.unwrap().unwrap();
    assert!(after_clear.deploy_command.is_none());

    // 5. Verify ClientReplicaStore preserves safe_commands & max_concurrent via ProjectUpdated replay
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");
    let replayed = store.replay_since(0, 100).await.expect("replay");
    replica
        .apply_replica_batch("host-mac-pset", replayed)
        .await
        .expect("apply replica");
    let rep_projects = replica.list_projects("host-mac-pset").await.expect("list");
    assert_eq!(rep_projects.len(), 1);
    assert_eq!(rep_projects[0].default_branch, "develop");
    assert_eq!(rep_projects[0].max_concurrent, 6);
    assert_eq!(
        rep_projects[0].safe_commands,
        vec!["cargo test".to_owned(), "pnpm lint".to_owned()]
    );
    assert!(rep_projects[0].deploy_command.is_none());

    drop(mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}
