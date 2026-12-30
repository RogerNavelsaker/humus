use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn run_humus(store: &Path, state: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_humus"))
        .env("HUMUS_HOME", store)
        .env("HUMUS_STATE_HOME", state)
        .args(args)
        .output()
        .expect("failed to execute humus")
}

fn parse_json(output: &Output) -> Value {
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("invalid JSON output: {e}\nstdout: {stdout}\nstderr: {}", String::from_utf8_lossy(&output.stderr))
    })
}

#[test]
fn init_and_doctor_and_validate() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");

    let out = run_humus(&store, &state, &["--format", "json", "init"]);
    assert!(out.status.success());
    let v = parse_json(&out);
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["initialized"], true);

    assert!(store.join("humus.toml").is_file());
    assert!(store.join("AGENTS.md").is_file());
    assert!(store.join(".stignore").is_file());
    assert!(store.join("state/todos.jsonl").is_file());
    assert!(store.join("knowledge/distilled").is_dir());
    assert!(state.join("locks").is_dir());

    let doc = run_humus(&store, &state, &["--format", "json", "doctor"]);
    assert!(doc.status.success());
    assert_eq!(parse_json(&doc)["data"]["healthy"], true);

    let val = run_humus(&store, &state, &["--format", "json", "validate"]);
    assert!(val.status.success());
    assert_eq!(parse_json(&val)["data"]["valid"], true);

    // Sync conflict file causes validate to fail
    fs::write(
        store.join("knowledge/distilled/note.sync-conflict-20260101.md"),
        "conflict",
    )
    .unwrap();
    let val_fail = run_humus(&store, &state, &["--format", "json", "validate"]);
    assert!(!val_fail.status.success());
}

#[test]
fn todo_lifecycle_and_formats() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");
    assert!(run_humus(&store, &state, &["init"]).status.success());

    let add = run_humus(
        &store,
        &state,
        &["--robot", "todo", "add", "Ship humus MVP", "--scope", "rust"],
    );
    assert!(add.status.success());
    let add_json = parse_json(&add);
    let id = add_json["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(add_json["data"]["status"], "open");
    assert_eq!(add_json["data"]["scope"], "rust");

    // List open todos in table, json, toon
    let list_table = run_humus(&store, &state, &["--format", "table", "todo", "list"]);
    assert!(list_table.status.success());
    assert!(String::from_utf8_lossy(&list_table.stdout).contains("Ship humus MVP"));

    let list_toon = run_humus(&store, &state, &["--format", "toon", "todo", "list"]);
    assert!(list_toon.status.success());
    assert!(String::from_utf8_lossy(&list_toon.stdout).contains("ok: true"));

    // Done -> hidden from default list, visible with --all
    assert!(run_humus(&store, &state, &["todo", "done", &id]).status.success());
    let list_open = run_humus(&store, &state, &["--format", "json", "todo", "list"]);
    assert_eq!(parse_json(&list_open)["data"].as_array().unwrap().len(), 0);

    let list_all = run_humus(&store, &state, &["--format", "json", "todo", "list", "--all"]);
    assert_eq!(parse_json(&list_all)["data"].as_array().unwrap().len(), 1);

    // Reopen -> back in open list
    assert!(run_humus(&store, &state, &["todo", "reopen", &id]).status.success());
    let list_reopened = run_humus(&store, &state, &["--format", "json", "todo", "list"]);
    assert_eq!(parse_json(&list_reopened)["data"].as_array().unwrap().len(), 1);

    // Drop
    assert!(run_humus(&store, &state, &["todo", "drop", &id]).status.success());
    let list_after_drop = run_humus(&store, &state, &["--format", "json", "todo", "list"]);
    assert_eq!(parse_json(&list_after_drop)["data"].as_array().unwrap().len(), 0);
}

#[test]
fn scratch_promote_search_get_and_audit() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");
    assert!(run_humus(&store, &state, &["init"]).status.success());

    // Create scratchpad
    let new_s = run_humus(&store, &state, &["--format", "json", "scratch", "new", "unique-scratch-topic"]);
    assert!(new_s.status.success());

    let list_s = run_humus(&store, &state, &["--format", "json", "scratch", "list"]);
    assert!(list_s.status.success());
    assert_eq!(parse_json(&list_s)["data"].as_array().unwrap().len(), 1);

    let show_s = run_humus(&store, &state, &["--format", "json", "scratch", "show", "unique-scratch-topic"]);
    assert!(show_s.status.success());

    // Promote without evidence or --as-hypothesis fails
    let bad_promote = run_humus(&store, &state, &["--format", "json", "promote", "unique-scratch-topic"]);
    assert!(!bad_promote.status.success());

    // Promote as verified with evidence
    let good_promote = run_humus(
        &store,
        &state,
        &[
            "--format",
            "json",
            "promote",
            "unique-scratch-topic",
            "--evidence",
            "commit:abc123",
            "--title",
            "Verified Finding",
        ],
    );
    assert!(good_promote.status.success());
    let promoted = parse_json(&good_promote);
    let verified_id = promoted["data"]["id"].as_str().unwrap().to_owned();
    let verified_path = Path::new(promoted["data"]["path"].as_str().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(verified_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o444);
    }

    // Promote as hypothesis
    let hyp_promote = run_humus(
        &store,
        &state,
        &[
            "--format",
            "json",
            "promote",
            "unique-scratch-topic",
            "--as-hypothesis",
            "--reason",
            "needs benchmark",
            "--title",
            "Hypothesis Finding",
        ],
    );
    assert!(hyp_promote.status.success());

    // Search default excludes hypotheses and scratchpads
    let search_default = run_humus(&store, &state, &["--format", "json", "search", "Finding"]);
    assert!(search_default.status.success());
    let hits = parse_json(&search_default)["data"].as_array().unwrap().clone();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["id"], verified_id);
    assert_eq!(hits[0]["scope"], "global");
    assert_eq!(hits[0]["confidence"], "verified");

    // Search with --include-hypotheses returns both
    let search_all = run_humus(
        &store,
        &state,
        &["--format", "json", "search", "Finding", "--include-hypotheses"],
    );
    assert!(search_all.status.success());
    assert_eq!(parse_json(&search_all)["data"].as_array().unwrap().len(), 2);

    // Get by ID
    let get_out = run_humus(&store, &state, &["--format", "json", "get", &verified_id]);
    assert!(get_out.status.success());
    assert_eq!(parse_json(&get_out)["data"]["title"], "Verified Finding");

    // Audit
    let audit_out = run_humus(&store, &state, &["--format", "json", "audit"]);
    assert!(audit_out.status.success());
    let audit = parse_json(&audit_out);
    assert_eq!(audit["data"]["verified_count"], 1);
    assert_eq!(audit["data"]["hypothesis_count"], 1);
}

#[test]
fn capabilities_outputs_schema() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");

    for args in [
        &["--format", "json", "capabilities"][..],
        &["capabilities", "--format", "json"][..],
    ] {
        let cap = run_humus(&store, &state, args);
        assert!(cap.status.success());
        let v = parse_json(&cap);
        assert_eq!(v["ok"], true);
        assert_eq!(v["data"]["tool"], "humus");
        assert!(v["data"]["commands"].is_array());
    }

    let table = run_humus(&store, &state, &["capabilities", "--format", "table"]);
    assert!(table.status.success());
    let stdout = String::from_utf8_lossy(&table.stdout);
    assert!(stdout.contains("humus"));
}

#[test]
fn clap_parse_errors_and_quiet_json() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");

    for args in [
        &["--format", "json", "nonexistent-subcmd"][..],
        &["--robot", "nonexistent-subcmd"][..],
    ] {
        let out = run_humus(&store, &state, args);
        assert!(!out.status.success());
        assert_eq!(out.status.code(), Some(2));
        let v = parse_json(&out);
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "usage");
    }

    assert!(run_humus(&store, &state, &["init"]).status.success());
    let q_status = run_humus(&store, &state, &["--format", "json", "--quiet", "status"]);
    assert!(q_status.status.success());
    assert!(q_status.stdout.is_empty());

    let q_cap = run_humus(
        &store,
        &state,
        &["--format", "json", "--quiet", "capabilities"],
    );
    assert!(q_cap.status.success());
    assert!(q_cap.stdout.is_empty());
}

#[test]
fn corrupt_todos_refuses_mutating_writes() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");
    assert!(run_humus(&store, &state, &["init"]).status.success());

    let todos_path = store.join("state/todos.jsonl");
    let corrupt_content = "{\"id\":\"todo-1\",\"text\":\"ok\",\"status\":\"open\",\"scope\":null,\"created_at\":\"2026-01-01T00:00:00Z\",\"updated_at\":\"2026-01-01T00:00:00Z\"}\n{bad json\n";
    fs::write(&todos_path, corrupt_content).unwrap();

    let add_out = run_humus(&store, &state, &["--format", "json", "todo", "add", "new"]);
    assert!(!add_out.status.success());
    let done_out = run_humus(
        &store,
        &state,
        &["--format", "json", "todo", "done", "todo-1"],
    );
    assert!(!done_out.status.success());

    assert_eq!(fs::read_to_string(&todos_path).unwrap(), corrupt_content);
}

#[test]
fn scratch_show_rejects_traversal_and_duplicate_evidence_disambiguated() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");
    assert!(run_humus(&store, &state, &["init"]).status.success());

    let trav = run_humus(
        &store,
        &state,
        &["--format", "json", "scratch", "show", "../../etc/hosts"],
    );
    assert!(!trav.status.success());

    assert!(run_humus(&store, &state, &["scratch", "new", "dup-ev"]).status.success());
    let d1 = tmp.path().join("d1");
    let d2 = tmp.path().join("d2");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();
    fs::write(d1.join("log.txt"), "first").unwrap();
    fs::write(d2.join("log.txt"), "second").unwrap();

    let ev1 = format!("file:{}", d1.join("log.txt").display());
    let ev2 = format!("file:{}", d2.join("log.txt").display());
    let prom = run_humus(
        &store,
        &state,
        &[
            "--format",
            "json",
            "promote",
            "dup-ev",
            "--evidence",
            &ev1,
            "--evidence",
            &ev2,
        ],
    );
    assert!(prom.status.success());
    let pv = parse_json(&prom);
    let evs = pv["data"]["evidence"].as_array().unwrap();
    assert_eq!(evs.len(), 2);
    assert_ne!(evs[0], evs[1]);
}

#[test]
fn validate_rejects_empty_evidence_and_skips_sync_conflict_in_search_status() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");
    assert!(run_humus(&store, &state, &["init"]).status.success());

    // Verified note with empty evidence: []
    let note_path = store.join("knowledge/distilled/note-empty-ev.md");
    fs::write(
        &note_path,
        "---\r\nid: note-empty-ev\r\ntitle: \"Empty\"\r\nconfidence: verified\r\nevidence: []\r\ncreated_at: 2026-01-01T00:00:00Z\r\n---\r\n\r\nBody\r\n",
    )
    .unwrap();
    let val = run_humus(&store, &state, &["--format", "json", "validate"]);
    assert!(!val.status.success());
    fs::remove_file(&note_path).unwrap();

    // Sync conflict skipped in search & status
    fs::write(
        store.join("knowledge/distilled/note.sync-conflict-20260101.md"),
        "---\nid: c1\ntitle: \"Conflict\"\nconfidence: verified\nevidence: [a]\ncreated_at: 2026-01-01T00:00:00Z\n---\n\nuniquekeyword\n",
    )
    .unwrap();
    let search = run_humus(&store, &state, &["--format", "json", "search", "uniquekeyword"]);
    assert!(search.status.success());
    assert_eq!(parse_json(&search)["data"].as_array().unwrap().len(), 0);

    let status = run_humus(&store, &state, &["--format", "json", "status"]);
    assert!(status.status.success());
    assert_eq!(parse_json(&status)["data"]["notes_verified"], 0);
    assert_eq!(parse_json(&status)["data"]["sync_conflicts"], 1);
}

#[test]
fn capabilities_includes_nested_todo_and_scratch_subcommands() {
    let tmp = TempDir::new().unwrap();
    let store = tmp.path().join("store");
    let state = tmp.path().join("state");
    let cap = run_humus(&store, &state, &["--format", "json", "capabilities"]);
    assert!(cap.status.success());
    let v = parse_json(&cap);
    let cmds = v["data"]["commands"].as_array().unwrap();
    let todo = cmds.iter().find(|c| c["name"] == "todo add");
    assert!(todo.is_some());
    let scratch = cmds.iter().find(|c| c["name"] == "scratch new");
    assert!(scratch.is_some());
}
