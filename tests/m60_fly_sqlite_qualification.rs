//! Local end-to-end Fly/SQLite qualification against the compiled `atom`
//! binary (`env!("CARGO_BIN_EXE_atom")`), covering CLI subcommands, single-owner
//! SQLite maintenance locking, `--lock-wait-secs` handoff, `--no-grpc` readiness,
//! graceful `SIGTERM` WAL checkpoint + lock cleanup, offline `sqlite backup` &
//! `sqlite verify-restore`, isolated restore verification, and `autostart`
//! restart continuity.
#![cfg(unix)]

use std::{
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::Client;
use ring::digest;
use serde_json::{json, Value};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};
use uuid::Uuid;

struct Workspace {
    root: PathBuf,
    db_path: PathBuf,
    blobs_dir: PathBuf,
    backups_dir: PathBuf,
    restored_dir: PathBuf,
    bootstrap_file: PathBuf,
    spec_v1_file: PathBuf,
    spec_v2_file: PathBuf,
    spec_bad_file: PathBuf,
    tenant_id: Uuid,
    app_id: Uuid,
    kek_b64: String,
    admin_secret: String,
}

impl Workspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("atom-m60-qual-{}", Uuid::new_v4()));
        let data_dir = root.join("data");
        let blobs_dir = root.join("blobs");
        let backups_dir = root.join("backups");
        let restored_dir = root.join("restored");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&blobs_dir).unwrap();
        std::fs::create_dir_all(&backups_dir).unwrap();
        std::fs::create_dir_all(&restored_dir).unwrap();

        let bootstrap_file = root.join("bootstrap.yaml");
        let tenant_id = Uuid::new_v4();
        let app_id = Uuid::new_v4();
        std::fs::write(
            &bootstrap_file,
            format!("tenants:\n  - id: {tenant_id}\n    name: fly-qual\n    alias: fly-qual\n"),
        )
        .unwrap();

        let spec_v1_file = root.join("spec-v1.yaml");
        std::fs::write(
            &spec_v1_file,
            format!(
                "\
schema_version: 1
app:
  id: {app_id}
  key: fly-qual-app
  name: Fly Qual App
  environment: production
  tenant_id: {tenant_id}
auth:
  default_member_roles: [member]
collections:
  - kind: task
    display_name: Tasks
    enforced: true
    schema:
      version: 1
      json_schema:
        type: object
        additionalProperties: false
        required: [title]
        properties:
          title: {{ type: string }}
          status: {{ type: string }}
permission_blocks:
  - key: member-task-create
    scope:
      mode: object_type
      tenant_id: {tenant_id}
      object_kind: resource
      object_type: resource:task
    actions: [create]
    effect: allow
  - key: member-task-owner
    scope:
      mode: owner
      tenant_id: {tenant_id}
      object_kind: resource
      object_type: resource:task
    actions: [read, write, manage, delete]
    effect: allow
roles:
  - key: member
    name: member
    permission_blocks: [member-task-create, member-task-owner]
"
            ),
        )
        .unwrap();

        let spec_v2_file = root.join("spec-v2.json");
        std::fs::write(
            &spec_v2_file,
            serde_json::to_string_pretty(&json!({
                "schema_version": 1,
                "app": {
                    "id": app_id,
                    "key": "fly-qual-app",
                    "name": "Fly Qual App",
                    "environment": "production",
                    "tenant_id": tenant_id,
                },
                "auth": {
                    "default_member_roles": ["member"],
                },
                "collections": [
                    {
                        "kind": "task",
                        "display_name": "Tasks",
                        "enforced": true,
                        "schema": {
                            "version": 2,
                            "json_schema": {
                                "type": "object",
                                "additionalProperties": false,
                                "required": ["title"],
                                "properties": {
                                    "title": { "type": "string" },
                                    "status": { "type": "string" },
                                    "priority": { "type": "string" }
                                }
                            }
                        }
                    }
                ],
                "permission_blocks": [
                    {
                        "key": "member-task-create",
                        "scope": {
                            "mode": "object_type",
                            "tenant_id": tenant_id,
                            "object_kind": "resource",
                            "object_type": "resource:task"
                        },
                        "actions": ["create"],
                        "effect": "allow"
                    },
                    {
                        "key": "member-task-owner",
                        "scope": {
                            "mode": "owner",
                            "tenant_id": tenant_id,
                            "object_kind": "resource",
                            "object_type": "resource:task"
                        },
                        "actions": ["read", "write", "manage", "delete"],
                        "effect": "allow"
                    }
                ],
                "roles": [
                    {
                        "key": "member",
                        "name": "member",
                        "permission_blocks": ["member-task-create", "member-task-owner"]
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let spec_bad_file = root.join("spec-bad.yaml");
        std::fs::write(
            &spec_bad_file,
            format!(
                "\
schema_version: 1
app:
  id: {app_id}
  key: fly-qual-app
  name: Fly Qual App
  environment: production
  tenant_id: {tenant_id}
collections:
  - kind: task
    display_name: Tasks
    enforced: true
    schema:
      version: 2
      json_schema:
        type: object
        additionalProperties: false
        required: [title, priority]
        properties:
          title: {{ type: string }}
          status: {{ type: string }}
          priority: {{ type: string }}
"
            ),
        )
        .unwrap();

        Self {
            db_path: data_dir.join("atom.db"),
            blobs_dir,
            backups_dir,
            restored_dir,
            bootstrap_file,
            spec_v1_file,
            spec_v2_file,
            spec_bad_file,
            tenant_id,
            app_id,
            root,
            kek_b64: STANDARD.encode([42_u8; 32]),
            admin_secret: "Fly-Sqlite-Qualification-42!".to_string(),
        }
    }

    fn db_url(&self) -> String {
        format!("sqlite://{}", self.db_path.display())
    }

    fn lock_path(&self) -> PathBuf {
        let mut os = self.db_path.as_os_str().to_owned();
        os.push(".atom-lock");
        PathBuf::from(os)
    }

    fn wal_path(&self) -> PathBuf {
        let mut os = self.db_path.as_os_str().to_owned();
        os.push("-wal");
        PathBuf::from(os)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct RunningAtom {
    child: Child,
    base: String,
    lock_path: PathBuf,
    wal_path: PathBuf,
}

impl Drop for RunningAtom {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl RunningAtom {
    async fn start(
        args: &[&str],
        db_url: &str,
        db_path: &Path,
        blobs_dir: &Path,
        ws: &Workspace,
        client: &Client,
    ) -> Self {
        let http = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let grpc = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let http_addr = http.local_addr().unwrap();
        let grpc_addr = grpc.local_addr().unwrap();
        let base = format!("http://{http_addr}");
        drop((http, grpc));

        let child = Command::new(env!("CARGO_BIN_EXE_atom"))
            .args(args)
            .env_clear()
            .env("DATABASE_URL", db_url)
            .env("LISTEN_ADDR", http_addr.to_string())
            .env("GRPC_ADDR", grpc_addr.to_string())
            .env("ATOM_PUBLIC_BASE_URL", &base)
            .env("ADMIN_SECRET", &ws.admin_secret)
            .env("ATOM_KEY_ENCRYPTION_KEY", &ws.kek_b64)
            .env("ATOM_KEY_ENCRYPTION_KEY_ID", "m60-qual:v1")
            .env("ATOM_REFRESH_TOKENS_ENABLED", "true")
            .env("ATOM_STORAGE_BACKEND", "local")
            .env("ATOM_STORAGE_LOCAL_PATH", blobs_dir)
            .env("ATOM_SELF_REGISTRATION_ENABLED", "true")
            .env("ATOM_ALLOW_UNVERIFIED_EMAIL_LOGIN", "true")
            .env("ATOM_LOG_LEVEL", "error")
            .env("ATOM_METRICS_ENABLED", "false")
            .env("ATOM_HTTP_SHUTDOWN_DRAIN_TIMEOUT_SECS", "5")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn atom server");

        let mut lock_os = db_path.as_os_str().to_owned();
        lock_os.push(".atom-lock");
        let mut wal_os = db_path.as_os_str().to_owned();
        wal_os.push("-wal");

        let mut instance = Self {
            child,
            base,
            lock_path: PathBuf::from(lock_os),
            wal_path: PathBuf::from(wal_os),
        };

        timeout(Duration::from_secs(30), async {
            loop {
                if let Some(status) = instance.child.try_wait().unwrap() {
                    panic!("Atom exited prematurely before readiness: {status}");
                }
                if let Ok(resp) = client
                    .get(format!("{}/health/ready", instance.base))
                    .send()
                    .await
                {
                    if resp.status().is_success() {
                        break;
                    }
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("Atom became ready within startup deadline");

        instance
    }

    async fn sigterm_and_wait(&mut self) {
        let pid = self.child.id().expect("child pid");
        let status = Command::new("/bin/kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status()
            .await
            .expect("send SIGTERM");
        assert!(status.success(), "kill -TERM failed");
        let exit = timeout(Duration::from_secs(10), self.child.wait())
            .await
            .expect("Atom stopped within drain deadline")
            .expect("wait on child");
        assert!(exit.success(), "graceful shutdown failed: {exit}");
        assert!(
            !self.lock_path.exists(),
            "SQLite lock file {} must be removed on graceful shutdown",
            self.lock_path.display()
        );
        if self.wal_path.exists() {
            let wal_len = std::fs::metadata(&self.wal_path).unwrap().len();
            assert_eq!(
                wal_len,
                0,
                "SQLite WAL {} must be truncated to 0 bytes on graceful shutdown",
                self.wal_path.display()
            );
        }
    }
}

async fn run_cli(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atom"));
    cmd.args(args)
        .env_clear()
        .env("ATOM_LOG_LEVEL", "error")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().await.expect("run atom cli")
}

async fn graph(client: &Client, base: &str, token: Option<&str>, query: &str) -> Value {
    let mut req = client
        .post(format!("{base}/graphql"))
        .json(&json!({ "query": query }));
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let body: Value = req
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        body.get("errors").is_none(),
        "unexpected GraphQL errors: {:?}",
        body["errors"]
    );
    body["data"].clone()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(bytes);
    hex::encode(ctx.finish().as_ref())
}

#[tokio::test]
async fn sqlite_cli_locking_backup_verify_restore_and_autostart_qualification() {
    let ws = Workspace::new();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    // 1. Offline CLI flags work without DATABASE_URL.
    let help = run_cli(&["--help"], &[]).await;
    assert!(help.status.success(), "--help failed");
    assert!(String::from_utf8_lossy(&help.stdout).contains("COMMANDS:"));
    let version = run_cli(&["--version"], &[]).await;
    assert!(version.status.success(), "--version failed");
    assert!(String::from_utf8_lossy(&version.stdout).contains("atom "));

    let db_url = ws.db_url();
    let blobs_str = ws.blobs_dir.to_str().unwrap();
    let boot_str = ws.bootstrap_file.to_str().unwrap();

    // 2. `atom migrate` & `atom bootstrap` initialize SQLite idempotently and release `.atom-lock`.
    let migrate = run_cli(&["migrate"], &[("DATABASE_URL", &db_url)]).await;
    assert!(
        migrate.status.success(),
        "atom migrate failed: {}",
        String::from_utf8_lossy(&migrate.stderr)
    );
    assert!(!ws.lock_path().exists());

    let bootstrap = run_cli(
        &["bootstrap", "--file", boot_str],
        &[
            ("DATABASE_URL", &db_url),
            ("ADMIN_SECRET", &ws.admin_secret),
            ("ATOM_KEY_ENCRYPTION_KEY", &ws.kek_b64),
            ("ATOM_KEY_ENCRYPTION_KEY_ID", "m60-qual:v1"),
        ],
    )
    .await;
    assert!(
        bootstrap.status.success(),
        "atom bootstrap failed: {}",
        String::from_utf8_lossy(&bootstrap.stderr)
    );
    assert!(!ws.lock_path().exists());

    // 2b. `atom appspec` CLI lifecycle: capabilities, get (empty), plan, apply, get (v1).
    let caps_out = run_cli(
        &["appspec", "capabilities", "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        caps_out.status.success(),
        "atom appspec capabilities failed: {}",
        String::from_utf8_lossy(&caps_out.stderr)
    );
    let caps_json: Value = serde_json::from_slice(&caps_out.stdout).unwrap();
    assert_eq!(caps_json["schema_version"], 1);
    let supported_caps = caps_json["supported_capabilities"].as_array().unwrap();
    assert!(supported_caps.iter().any(|v| v == "resource_profiles"));
    assert!(supported_caps.iter().any(|v| v == "collection_authz"));

    let tenant_id_str = ws.tenant_id.to_string();
    let app_id_str = ws.app_id.to_string();
    let spec_v1_str = ws.spec_v1_file.to_str().unwrap();
    let spec_v2_str = ws.spec_v2_file.to_str().unwrap();
    let spec_bad_str = ws.spec_bad_file.to_str().unwrap();

    let get_empty = run_cli(
        &["appspec", "get", "--tenant-id", &tenant_id_str, "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(get_empty.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&get_empty.stdout).unwrap(),
        Value::Null
    );

    let plan_v1 = run_cli(
        &["appspec", "plan", "--file", spec_v1_str, "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        plan_v1.status.success(),
        "atom appspec plan v1 failed: {}",
        String::from_utf8_lossy(&plan_v1.stderr)
    );
    let plan_v1_json: Value = serde_json::from_slice(&plan_v1.stdout).unwrap();
    assert_eq!(plan_v1_json["compatible"], true);
    assert!(plan_v1_json["creates"].as_u64().unwrap() > 0);
    assert!(!ws.lock_path().exists());

    let apply_v1 = run_cli(
        &["appspec", "apply", "--file", spec_v1_str, "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        apply_v1.status.success(),
        "atom appspec apply v1 failed: {}",
        String::from_utf8_lossy(&apply_v1.stderr)
    );
    let apply_v1_json: Value = serde_json::from_slice(&apply_v1.stdout).unwrap();
    assert_eq!(apply_v1_json["revision"], 1);
    assert!(!ws.lock_path().exists());
    if ws.wal_path().exists() {
        assert_eq!(std::fs::metadata(ws.wal_path()).unwrap().len(), 0);
    }

    let get_v1 = run_cli(
        &["appspec", "get", "--tenant-id", &tenant_id_str, "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(get_v1.status.success());
    let get_v1_json: Value = serde_json::from_slice(&get_v1.stdout).unwrap();
    assert_eq!(get_v1_json["app_id"], app_id_str);
    assert_eq!(get_v1_json["current_revision"], 1);

    // 3. `atom api --no-grpc` serves HTTP and reports `grpc_ready.status == "disabled"`.
    {
        let mut api = RunningAtom::start(
            &["api", "--no-grpc"],
            &db_url,
            &ws.db_path,
            &ws.blobs_dir,
            &ws,
            &client,
        )
        .await;
        let ready: Value = client
            .get(format!("{}/health/ready", api.base))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ready["status"], "ok");
        assert_eq!(ready["grpc_ready"]["status"], "disabled");
        api.sigterm_and_wait().await;
    }

    // 4. `atom serve` + lock contention checks + CRUD/batch/file/refresh-token + `--lock-wait-secs`.
    let snap_path = ws.backups_dir.join("snap.db");
    let snap_str = snap_path.to_str().unwrap();
    let contended_backup_path = ws.backups_dir.join("contended.db");
    let contended_backup_str = contended_backup_path.to_str().unwrap();

    let mut primary = RunningAtom::start(
        &["serve"],
        &db_url,
        &ws.db_path,
        &ws.blobs_dir,
        &ws,
        &client,
    )
    .await;

    let ready: Value = client
        .get(format!("{}/health/ready", primary.base))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ready["status"], "ok");
    assert_eq!(ready["grpc_ready"]["status"], "ok");

    // Concurrent maintenance commands must fail fast with owner diagnostics.
    for (args, extra_env) in [
        (vec!["migrate"], vec![]),
        (
            vec!["worker"],
            vec![
                ("ATOM_KEY_ENCRYPTION_KEY", ws.kek_b64.as_str()),
                ("ATOM_STORAGE_BACKEND", "local"),
                ("ATOM_STORAGE_LOCAL_PATH", blobs_str),
            ],
        ),
        (
            vec!["sqlite", "backup", "--out", contended_backup_str],
            vec![],
        ),
    ] {
        let mut env = vec![("DATABASE_URL", db_url.as_str())];
        env.extend(extra_env);
        let out = run_cli(&args, &env).await;
        assert!(
            !out.status.success(),
            "`atom {:?}` must fail while primary owns SQLite",
            args
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("already owns this SQLite database"),
            "unexpected contention error for {:?}: {stderr}",
            args
        );
    }

    // Login -> receive access + refresh token.
    let login: Value = client
        .post(format!("{}/auth/login", primary.base))
        .json(&json!({
            "identifier": atom::config::ADMIN_ENTITY_ID,
            "secret": ws.admin_secret,
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["token"].as_str().expect("access token").to_string();
    let refresh_token = login["refresh_token"]
        .as_str()
        .expect("refresh token")
        .to_string();

    // Create + batch-update resource inside AppSpec tenant with expectedRevision & idempotency replay.
    let created = graph(
        &client,
        &primary.base,
        Some(&token),
        &format!(
            r#"mutation {{ createResource(input: {{ kind: "task", tenantId: "{tenant_id_str}", name: "fly-task-1", attributes: {{ title: "Ship SQLite" }} }}) {{ id revision name attributes }} }}"#
        ),
    )
    .await;
    let resource_id = created["createResource"]["id"]
        .as_str()
        .expect("resource id")
        .to_string();
    assert_eq!(created["createResource"]["revision"], 1);

    let req_id = Uuid::new_v4();
    let commit_q = format!(
        r#"mutation {{ commitObjectChanges(requestId: "{req_id}", changes: [{{ objectKind: "resource", operation: "update", id: "{resource_id}", expectedRevision: 1, attributes: {{ title: "Ship SQLite", status: "verified" }} }}]) }}"#
    );
    let committed = graph(&client, &primary.base, Some(&token), &commit_q).await;
    assert_eq!(
        committed["commitObjectChanges"]["objects"][0]["revision"],
        2
    );
    let replayed = graph(&client, &primary.base, Some(&token), &commit_q).await;
    assert_eq!(replayed, committed);

    // Upload a file and mint a signed download URL.
    let file_bytes = b"\x89PNG\r\n\x1a\nhello fly sqlite qualification payload";
    let expected_sha = sha256_hex(file_bytes);
    let uploaded: Value = client
        .post(format!("{}/files?name=artifact.png", primary.base))
        .bearer_auth(&token)
        .header("Content-Type", "image/png")
        .body(file_bytes.to_vec())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let file_id = uploaded["id"].as_str().expect("file id").to_string();
    assert_eq!(uploaded["sha256"], expected_sha);

    let signed: Value = client
        .post(format!("{}/files/{file_id}/signed-url", primary.base))
        .bearer_auth(&token)
        .json(&json!({ "expires_in": 300 }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let signed_url = url::Url::parse(signed["url"].as_str().expect("signed url")).unwrap();

    // Verify `--lock-wait-secs` succeeds once `SIGTERM` drains the primary server.
    let wait_db_url = db_url.clone();
    let waiting_checkpoint = tokio::spawn(async move {
        run_cli(
            &["sqlite", "checkpoint", "--lock-wait-secs", "10", "--json"],
            &[("DATABASE_URL", wait_db_url.as_str())],
        )
        .await
    });
    sleep(Duration::from_millis(150)).await;
    primary.sigterm_and_wait().await;
    drop(primary);

    let wait_output = timeout(Duration::from_secs(10), waiting_checkpoint)
        .await
        .expect("waiting checkpoint finished")
        .unwrap();
    assert!(
        wait_output.status.success(),
        "checkpoint with --lock-wait-secs failed: {}",
        String::from_utf8_lossy(&wait_output.stderr)
    );
    let wait_json: Value = serde_json::from_slice(&wait_output.stdout).unwrap();
    assert_eq!(wait_json["checkpointed"], true);
    assert!(!ws.lock_path().exists());

    // 4b. Offline AppSpec incompatibility detection & compatible v2 regeneration.
    let plan_bad = run_cli(
        &[
            "appspec",
            "plan",
            "--file",
            spec_bad_str,
            "--expected-revision",
            "1",
            "--json",
        ],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        !plan_bad.status.success(),
        "incompatible AppSpec plan must exit non-zero"
    );
    let plan_bad_json: Value = serde_json::from_slice(&plan_bad.stdout).unwrap();
    assert_eq!(plan_bad_json["compatible"], false);
    assert!(plan_bad_json["blocked"].as_u64().unwrap() > 0);
    assert!(!ws.lock_path().exists());

    let plan_v2 = run_cli(
        &[
            "appspec",
            "plan",
            "--file",
            spec_v2_str,
            "--expected-revision",
            "1",
            "--json",
        ],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        plan_v2.status.success(),
        "compatible AppSpec v2 plan failed: {}",
        String::from_utf8_lossy(&plan_v2.stderr)
    );
    let plan_v2_json: Value = serde_json::from_slice(&plan_v2.stdout).unwrap();
    assert_eq!(plan_v2_json["compatible"], true);
    assert_eq!(plan_v2_json["revision_matches"], true);

    let apply_v2 = run_cli(
        &[
            "appspec",
            "apply",
            "--file",
            spec_v2_str,
            "--expected-revision",
            "1",
            "--json",
        ],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        apply_v2.status.success(),
        "compatible AppSpec v2 apply failed: {}",
        String::from_utf8_lossy(&apply_v2.stderr)
    );
    let apply_v2_json: Value = serde_json::from_slice(&apply_v2.stdout).unwrap();
    assert_eq!(apply_v2_json["revision"], 2);
    assert!(!ws.lock_path().exists());
    if ws.wal_path().exists() {
        assert_eq!(std::fs::metadata(ws.wal_path()).unwrap().len(), 0);
    }

    let get_v2 = run_cli(
        &["appspec", "get", "--app-id", &app_id_str, "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(get_v2.status.success());
    let get_v2_json: Value = serde_json::from_slice(&get_v2.stdout).unwrap();
    assert_eq!(get_v2_json["current_revision"], 2);

    // 5. Offline `atom sqlite backup` and `atom sqlite verify-restore` (without DATABASE_URL).
    let backup_out = run_cli(
        &[
            "sqlite",
            "backup",
            "--out",
            snap_str,
            "--blobs-dir",
            blobs_str,
            "--json",
        ],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        backup_out.status.success(),
        "sqlite backup failed: {}",
        String::from_utf8_lossy(&backup_out.stderr)
    );
    let backup_json: Value = serde_json::from_slice(&backup_out.stdout).unwrap();
    assert!(backup_json["size_bytes"].as_u64().unwrap() > 0);
    assert!(backup_json["migration_count"].as_i64().unwrap() > 0);
    assert!(backup_json["blob_count"].as_u64().unwrap() >= 1);

    let verify_out = run_cli(
        &["sqlite", "verify-restore", "--file", snap_str, "--json"],
        &[],
    )
    .await;
    assert!(
        verify_out.status.success(),
        "sqlite verify-restore failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_json: Value = serde_json::from_slice(&verify_out.stdout).unwrap();
    assert_eq!(verify_json["integrity_ok"], true);
    assert_eq!(verify_json["foreign_keys_ok"], true);
    assert_eq!(verify_json["failed_migrations"], 0);
    assert_eq!(verify_json["sha256"], backup_json["sha256"]);

    // 6. Boot isolated restored instance from backup + blobs and verify data + file + refresh token.
    let restored_db = ws.restored_dir.join("atom.db");
    let restored_blobs = ws.restored_dir.join("blobs");
    std::fs::copy(&snap_path, &restored_db).unwrap();
    copy_dir_all(&ws.backups_dir.join("snap.db.blobs"), &restored_blobs);
    let restored_db_url = format!("sqlite://{}", restored_db.display());

    {
        let mut restored = RunningAtom::start(
            &["serve"],
            &restored_db_url,
            &restored_db,
            &restored_blobs,
            &ws,
            &client,
        )
        .await;

        let refreshed = graph(
            &client,
            &restored.base,
            None,
            &format!(
                r#"mutation {{ refreshToken(input: {{ refreshToken: "{refresh_token}" }}) {{ accessToken refreshToken }} }}"#
            ),
        )
        .await;
        let restored_token = refreshed["refreshToken"]["accessToken"]
            .as_str()
            .expect("restored accessToken")
            .to_string();
        assert_ne!(
            refreshed["refreshToken"]["refreshToken"].as_str().unwrap(),
            refresh_token
        );

        let fetched = graph(
            &client,
            &restored.base,
            Some(&restored_token),
            &format!(r#"{{ resource(id: "{resource_id}") {{ id revision attributes }} }}"#),
        )
        .await;
        assert_eq!(fetched["resource"]["revision"], 2);
        assert_eq!(fetched["resource"]["attributes"]["status"], "verified");

        let download_url = format!(
            "{}{}?{}",
            restored.base,
            signed_url.path(),
            signed_url.query().unwrap_or("")
        );
        let downloaded = client
            .get(download_url)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(downloaded.as_ref(), file_bytes);

        restored.sigterm_and_wait().await;
    }

    // 7. `autostart` simulation: restart primary `atom serve` directly on original DB.
    {
        let mut restarted = RunningAtom::start(
            &["serve"],
            &db_url,
            &ws.db_path,
            &ws.blobs_dir,
            &ws,
            &client,
        )
        .await;

        let refreshed = graph(
            &client,
            &restarted.base,
            None,
            &format!(
                r#"mutation {{ refreshToken(input: {{ refreshToken: "{refresh_token}" }}) {{ accessToken refreshToken }} }}"#
            ),
        )
        .await;
        let restarted_token = refreshed["refreshToken"]["accessToken"]
            .as_str()
            .expect("restarted accessToken")
            .to_string();

        let fetched = graph(
            &client,
            &restarted.base,
            Some(&restarted_token),
            &format!(r#"{{ resource(id: "{resource_id}") {{ id revision attributes }} }}"#),
        )
        .await;
        assert_eq!(fetched["resource"]["revision"], 2);

        let created_v2 = graph(
            &client,
            &restarted.base,
            Some(&restarted_token),
            &format!(
                r#"mutation {{ createResource(input: {{ kind: "task", tenantId: "{tenant_id_str}", name: "fly-task-v2", attributes: {{ title: "Post-regen", priority: "p1" }} }}) {{ id revision attributes }} }}"#
            ),
        )
        .await;
        assert_eq!(created_v2["createResource"]["revision"], 1);
        assert_eq!(created_v2["createResource"]["attributes"]["priority"], "p1");

        restarted.sigterm_and_wait().await;
    }

    // 8. Run `atom job refresh-tokens --json` and `atom worker` + SIGTERM cleanly.
    let job_out = run_cli(
        &["job", "refresh-tokens", "--json"],
        &[("DATABASE_URL", &db_url)],
    )
    .await;
    assert!(
        job_out.status.success(),
        "atom job refresh-tokens failed: {}",
        String::from_utf8_lossy(&job_out.stderr)
    );
    assert!(!ws.lock_path().exists());

    let mut worker_child = Command::new(env!("CARGO_BIN_EXE_atom"))
        .args(["worker"])
        .env_clear()
        .env("DATABASE_URL", &db_url)
        .env("ATOM_KEY_ENCRYPTION_KEY", &ws.kek_b64)
        .env("ATOM_KEY_ENCRYPTION_KEY_ID", "m60-qual:v1")
        .env("ATOM_REFRESH_TOKENS_ENABLED", "true")
        .env("ATOM_STORAGE_BACKEND", "local")
        .env("ATOM_STORAGE_LOCAL_PATH", blobs_str)
        .env("ATOM_LOG_LEVEL", "error")
        .env("ATOM_METRICS_ENABLED", "false")
        .env("ATOM_HTTP_SHUTDOWN_DRAIN_TIMEOUT_SECS", "5")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn atom worker");

    timeout(Duration::from_secs(10), async {
        while !ws.lock_path().exists() {
            if let Some(status) = worker_child.try_wait().unwrap() {
                panic!("atom worker exited prematurely: {status}");
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("atom worker acquired SQLite lock");

    let kill_status = Command::new("/bin/kill")
        .arg("-TERM")
        .arg(worker_child.id().unwrap().to_string())
        .status()
        .await
        .unwrap();
    assert!(kill_status.success());
    let worker_exit = timeout(Duration::from_secs(10), worker_child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(worker_exit.success(), "worker SIGTERM exit failed");
    assert!(!ws.lock_path().exists());
}

fn copy_dir_all(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &target);
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
