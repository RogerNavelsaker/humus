use crate::cli::{Cli, Command, ScratchAction, TodoAction};
use crate::models::{
    Confidence, GlobalTodo, NoteFrontmatter, SearchHit, TodoStatus, next_id, now_utc_rfc3339,
};
use crate::store::StorePaths;
use clap::CommandFactory;
use rhizome::capabilities::{format_capabilities, from_clap};
use rhizome::completions::generate_completions;
use rhizome::jsonl::{atomic_write, atomic_write_jsonl, read_jsonl_lenient};
use rhizome::lock::{FileLock, LockMode};
use rhizome::output::{Envelope, ExitCode, OutputArgs, OutputMode};
use rhizome::ui;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug)]
pub struct AppError {
    pub code: ExitCode,
    pub message: String,
}

impl AppError {
    pub fn usage(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::Usage,
            message: msg.into(),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::NotFound,
            message: msg.into(),
        }
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::Conflict,
            message: msg.into(),
        }
    }

    pub fn general(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::General,
            message: msg.into(),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(err: anyhow::Error) -> Self {
        Self::general(err.to_string())
    }
}

impl From<io::Error> for AppError {
    fn from(err: io::Error) -> Self {
        Self::general(err.to_string())
    }
}

impl From<rhizome::jsonl::StoreError> for AppError {
    fn from(err: rhizome::jsonl::StoreError) -> Self {
        Self::general(err.to_string())
    }
}

pub fn render_success<T: Serialize>(
    data: &T,
    table_text: Option<String>,
    output: &OutputArgs,
) -> Result<(), AppError> {
    if output.quiet {
        return Ok(());
    }
    let mode = output.resolve();
    match mode {
        OutputMode::Table => {
            if let Some(text) = table_text {
                println!("{text}");
            } else {
                let json = Envelope::success(data)
                    .to_json()
                    .map_err(|e| AppError::general(e.to_string()))?;
                println!("{json}");
            }
        }
        OutputMode::Json | OutputMode::Robot | OutputMode::Toon => {
            let serialized = Envelope::success(data)
                .serialize(mode)
                .map_err(|e| AppError::general(e.to_string()))?;
            println!("{serialized}");
        }
    }
    Ok(())
}

pub fn run(command: Command, output: &OutputArgs) -> Result<(), AppError> {
    match command {
        Command::Capabilities => {
            if output.quiet {
                return Ok(());
            }
            let cmd = Cli::command();
            let schema = from_clap("humus", &cmd);
            let mode = output.resolve();
            let text = format_capabilities(&schema, mode)
                .map_err(|e| AppError::general(e.to_string()))?;
            println!("{text}");
            return Ok(());
        }
        Command::Completions { shell } => {
            let mut cmd = Cli::command();
            generate_completions(&mut cmd, shell, &mut io::stdout());
            return Ok(());
        }
        _ => {}
    }

    let paths = StorePaths::resolve()?;
    match command {
        Command::Init => cmd_init(&paths, output),
        Command::Todo { action } => cmd_todo(&paths, action, output),
        Command::Scratch { action } => cmd_scratch(&paths, action, output),
        Command::Promote {
            scratch,
            evidence,
            title,
            as_hypothesis,
            reason,
        } => cmd_promote(&paths, &scratch, evidence, title, as_hypothesis, reason, output),
        Command::Search {
            query,
            include_hypotheses,
            limit,
        } => cmd_search(&paths, &query, include_hypotheses, limit, output),
        Command::Get { id_or_path } => cmd_get(&paths, &id_or_path, output),
        Command::Validate => cmd_validate(&paths, output),
        Command::Audit => cmd_audit(&paths, output),
        Command::Doctor => cmd_doctor(&paths, output),
        Command::Status => cmd_status(&paths, output),
        Command::Capabilities | Command::Completions { .. } => unreachable!(),
    }
}

#[derive(Serialize)]
struct InitResult {
    store_root: String,
    state_root: String,
    initialized: bool,
}

fn cmd_init(paths: &StorePaths, output: &OutputArgs) -> Result<(), AppError> {
    let dirs = [
        paths.store_root.clone(),
        paths.state_root.clone(),
        paths.locks_dir(),
        paths.scratchpad_dir(),
        paths.jobs_dir(),
        paths.overflow_dir(),
        paths.evidence_dir(),
        paths.logs_dir(),
        paths.store_root.join("state"),
        paths.store_root.join("knowledge/distilled"),
        paths.store_root.join("knowledge/wiki"),
        paths.store_root.join("knowledge/episodes"),
        paths.store_root.join("knowledge/evidence"),
    ];
    for dir in &dirs {
        fs::create_dir_all(dir)?;
    }

    let toml_path = paths.store_root.join("humus.toml");
    if !toml_path.exists() {
        atomic_write(&toml_path, b"version = 1\n")?;
    }

    let agents_path = paths.store_root.join("AGENTS.md");
    if !agents_path.exists() {
        atomic_write(
            &agents_path,
            b"# humus\n\nGlobal cross-repo memory and todo store.\n",
        )?;
    }

    let stignore_path = paths.store_root.join(".stignore");
    if !stignore_path.exists() {
        let stignore = "\
state/scratchpad/
state/jobs/
state/overflow/
state/evidence/
state/logs/
";
        atomic_write(&stignore_path, stignore.as_bytes())?;
    }

    let todos_path = paths.todos_path();
    if !todos_path.exists() {
        atomic_write(&todos_path, b"")?;
    }

    let res = InitResult {
        store_root: paths.store_root.display().to_string(),
        state_root: paths.state_root.display().to_string(),
        initialized: true,
    };
    let rows = vec![
        vec!["store_root".to_owned(), res.store_root.clone()],
        vec!["state_root".to_owned(), res.state_root.clone()],
        vec!["initialized".to_owned(), res.initialized.to_string()],
    ];
    let table = ui::table(&["KEY", "VALUE"], &rows);
    render_success(&res, Some(table), output)
}

fn read_todos_lenient(path: &Path) -> Result<(Vec<GlobalTodo>, Vec<String>), AppError> {
    if !path.exists() {
        return Ok((Vec::new(), Vec::new()));
    }
    let (todos, errors) = read_jsonl_lenient::<GlobalTodo>(path)?;
    let err_msgs = errors
        .into_iter()
        .map(|(line, err)| format!("line {line}: {err}"))
        .collect();
    Ok((todos, err_msgs))
}

fn write_todos(path: &Path, todos: &[GlobalTodo]) -> Result<(), AppError> {
    atomic_write_jsonl(path, todos)?;
    Ok(())
}

fn cmd_todo(paths: &StorePaths, action: TodoAction, output: &OutputArgs) -> Result<(), AppError> {
    match action {
        TodoAction::Add { text, scope } => {
            if text.trim().is_empty() {
                return Err(AppError::usage("todo text cannot be empty"));
            }
            let todo = paths.with_todos_lock(|| {
                let (mut todos, bad_lines) = read_todos_lenient(&paths.todos_path())
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                if !bad_lines.is_empty() {
                    return Err(anyhow::anyhow!(
                        "refusing to write todos.jsonl with {} corrupt line(s) ({})",
                        bad_lines.len(),
                        bad_lines.join("; ")
                    ));
                }
                let now = now_utc_rfc3339();
                let todo = GlobalTodo {
                    id: next_id("todo"),
                    text,
                    status: TodoStatus::Open,
                    scope,
                    created_at: now.clone(),
                    updated_at: now,
                };
                todos.push(todo.clone());
                write_todos(&paths.todos_path(), &todos)
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                Ok(todo)
            })?;
            let table = format!("Added {} ({})", todo.id, todo.text);
            render_success(&todo, Some(table), output)
        }
        TodoAction::List { all, scope } => {
            let (todos, _) = paths.with_todos_lock_shared(|| {
                read_todos_lenient(&paths.todos_path()).map_err(|e| anyhow::anyhow!(e.message))
            })?;
            let filtered: Vec<GlobalTodo> = todos
                .into_iter()
                .filter(|t| all || t.status == TodoStatus::Open)
                .filter(|t| match &scope {
                    Some(s) => t.scope.as_deref() == Some(s.as_str()),
                    None => true,
                })
                .collect();
            let rows: Vec<Vec<String>> = filtered
                .iter()
                .map(|t| {
                    vec![
                        t.id.clone(),
                        t.status.to_string(),
                        t.scope.clone().unwrap_or_else(|| "-".to_owned()),
                        t.text.clone(),
                    ]
                })
                .collect();
            let table = ui::table(&["ID", "STATUS", "SCOPE", "TEXT"], &rows);
            render_success(&filtered, Some(table), output)
        }
        TodoAction::Done { id } => update_todo_status(paths, &id, TodoStatus::Done, output),
        TodoAction::Reopen { id } => update_todo_status(paths, &id, TodoStatus::Open, output),
        TodoAction::Drop { id } => update_todo_status(paths, &id, TodoStatus::Dropped, output),
    }
}

fn update_todo_status(
    paths: &StorePaths,
    id: &str,
    status: TodoStatus,
    output: &OutputArgs,
) -> Result<(), AppError> {
    let mut not_found = false;
    let updated = paths.with_todos_lock(|| {
        let (mut todos, bad_lines) =
            read_todos_lenient(&paths.todos_path()).map_err(|e| anyhow::anyhow!(e.message))?;
        if !bad_lines.is_empty() {
            return Err(anyhow::anyhow!(
                "refusing to write todos.jsonl with {} corrupt line(s) ({})",
                bad_lines.len(),
                bad_lines.join("; ")
            ));
        }
        let now = now_utc_rfc3339();
        let Some(todo) = todos.iter_mut().find(|t| t.id == id) else {
            not_found = true;
            return Err(anyhow::anyhow!("todo not found: {id}"));
        };
        todo.status = status;
        todo.updated_at = now;
        let cloned = todo.clone();
        write_todos(&paths.todos_path(), &todos).map_err(|e| anyhow::anyhow!(e.message))?;
        Ok(cloned)
    });
    match updated {
        Ok(todo) => {
            let table = format!("Updated {} -> {}", todo.id, todo.status);
            render_success(&todo, Some(table), output)
        }
        Err(_) if not_found => Err(AppError::not_found(format!("todo not found: {id}"))),
        Err(e) => Err(AppError::general(e.to_string())),
    }
}

#[derive(Serialize)]
struct ScratchEntry {
    name: String,
    path: String,
}

#[derive(Serialize)]
struct ScratchContent {
    name: String,
    path: String,
    content: String,
}

fn resolve_scratch_path(paths: &StorePaths, name: &str) -> Result<PathBuf, AppError> {
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => {}
        _ => {
            return Err(AppError::usage(format!(
                "invalid scratchpad name: {name}"
            )));
        }
    }
    let file_name = if name.ends_with(".md") {
        name.to_owned()
    } else {
        format!("{name}.md")
    };
    Ok(paths.scratchpad_dir().join(file_name))
}

fn cmd_scratch(
    paths: &StorePaths,
    action: ScratchAction,
    output: &OutputArgs,
) -> Result<(), AppError> {
    match action {
        ScratchAction::New { name } => {
            let slug = name
                .trim()
                .trim_end_matches(".md")
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect::<String>();
            if slug.is_empty() {
                return Err(AppError::usage("scratchpad name cannot be empty"));
            }
            let path = paths.scratchpad_dir().join(format!("{slug}.md"));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(AppError::conflict(format!(
                        "scratchpad already exists: {}",
                        path.display()
                    )));
                }
                Err(e) => return Err(e.into()),
            };
            let body = format!("# {name}\n\n");
            io::Write::write_all(&mut file, body.as_bytes())?;
            let entry = ScratchEntry {
                name: format!("{slug}.md"),
                path: path.display().to_string(),
            };
            let table = format!("Created scratchpad {}", entry.path);
            render_success(&entry, Some(table), output)
        }
        ScratchAction::List => {
            let dir = paths.scratchpad_dir();
            let mut entries = Vec::new();
            if dir.exists() {
                for entry in fs::read_dir(&dir)? {
                    let entry = entry?;
                    let path = entry.path();
                    if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("md") {
                        entries.push(ScratchEntry {
                            name: entry.file_name().to_string_lossy().into_owned(),
                            path: path.display().to_string(),
                        });
                    }
                }
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            let rows: Vec<Vec<String>> = entries
                .iter()
                .map(|e| vec![e.name.clone(), e.path.clone()])
                .collect();
            let table = ui::table(&["NAME", "PATH"], &rows);
            render_success(&entries, Some(table), output)
        }
        ScratchAction::Show { name } => {
            let path = resolve_scratch_path(paths, &name)?;
            if !path.exists() {
                return Err(AppError::not_found(format!(
                    "scratchpad not found: {}",
                    path.display()
                )));
            }
            let content = fs::read_to_string(&path)?;
            let res = ScratchContent {
                name: path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or(name),
                path: path.display().to_string(),
                content: content.clone(),
            };
            render_success(&res, Some(content), output)
        }
    }
}

#[derive(Serialize)]
struct PromoteResult {
    id: String,
    title: String,
    confidence: Confidence,
    evidence: Vec<String>,
    path: String,
}

fn cmd_promote(
    paths: &StorePaths,
    scratch: &str,
    evidence: Vec<String>,
    title: Option<String>,
    as_hypothesis: bool,
    reason: Option<String>,
    output: &OutputArgs,
) -> Result<(), AppError> {
    let evidence: Vec<String> = evidence
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();

    if as_hypothesis {
        if reason.as_deref().map(str::trim).unwrap_or("").is_empty() {
            return Err(AppError::usage(
                "--as-hypothesis requires a non-empty --reason",
            ));
        }
    } else if evidence.is_empty() {
        return Err(AppError::usage(
            "promote requires at least one --evidence <ref> (or --as-hypothesis --reason <r>)",
        ));
    }

    let _promote_lock = FileLock::acquire(
        &paths.locks_dir().join("promote.lock"),
        LockMode::Exclusive,
        Duration::from_secs(5),
    )
    .map_err(|e| AppError::general(e.to_string()))?;
    let scratch_path = resolve_scratch_path(paths, scratch)?;
    if !scratch_path.exists() {
        return Err(AppError::not_found(format!(
            "scratchpad not found: {}",
            scratch_path.display()
        )));
    }
    let body = fs::read_to_string(&scratch_path)?;
    let id = next_id("note");
    let note_title = title.unwrap_or_else(|| {
        body.lines()
            .find_map(|l| l.trim().strip_prefix("# ").map(str::to_owned))
            .unwrap_or_else(|| id.clone())
    });
    let confidence = if as_hypothesis {
        Confidence::Hypothesis
    } else {
        Confidence::Verified
    };
    let created_at = now_utc_rfc3339();
    let authored_by = std::env::var("USER")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "humus".to_owned());
    let verified_by = if as_hypothesis {
        None
    } else {
        Some(authored_by.clone())
    };
    let content_sha = fnv1a_64_hex(body.as_bytes());

    let mut rewritten_evidence = Vec::with_capacity(evidence.len());
    for (idx, ev) in evidence.into_iter().enumerate() {
        if let Some(raw_path) = ev.strip_prefix("file:") {
            let src = PathBuf::from(raw_path);
            if !src.is_file() {
                return Err(AppError::not_found(format!(
                    "evidence file not found: {}",
                    src.display()
                )));
            }
            let file_name = src
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "excerpt.txt".to_owned());
            let dest_name = format!("{idx:02}-{file_name}");
            let raw_bytes = fs::read(&src)?;
            let excerpt = if raw_bytes.len() > 65_536 {
                let mut truncated = raw_bytes[..65_536].to_vec();
                let notice = format!(
                    "\n\n[truncated: original size {} bytes, kept 65536 bytes]\n",
                    raw_bytes.len()
                );
                truncated.extend_from_slice(notice.as_bytes());
                truncated
            } else {
                raw_bytes
            };
            let dest_ev = paths
                .knowledge_dir()
                .join("evidence")
                .join(&id)
                .join(&dest_name);
            atomic_write(&dest_ev, &excerpt)?;
            rewritten_evidence.push(format!("store:evidence/{id}/{dest_name}"));
        } else {
            rewritten_evidence.push(ev);
        }
    }

    let mut fm = String::new();
    fm.push_str("---\n");
    fm.push_str(&format!("id: {id}\n"));
    fm.push_str(&format!("title: {}\n", quote_yaml(&note_title)));
    fm.push_str(&format!("confidence: {confidence}\n"));
    fm.push_str("evidence:\n");
    for ev in &rewritten_evidence {
        fm.push_str(&format!("  - {}\n", quote_yaml(ev)));
    }
    fm.push_str(&format!("created_at: {created_at}\n"));
    if let Some(r) = &reason {
        fm.push_str(&format!("hypothesis_reason: {}\n", quote_yaml(r)));
    }
    fm.push_str(&format!("authored_by: {}\n", quote_yaml(&authored_by)));
    if let Some(vb) = &verified_by {
        fm.push_str(&format!("verified_by: {}\n", quote_yaml(vb)));
    }
    fm.push_str(&format!("content_sha: {}\n", quote_yaml(&content_sha)));
    fm.push_str("---\n\n");
    fm.push_str(&body);

    let dest = paths.distilled_dir().join(format!("{id}.md"));
    if dest.exists() {
        return Err(AppError::conflict(format!(
            "note already exists: {}",
            dest.display()
        )));
    }
    atomic_write(&dest, fm.as_bytes())?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o444);
        fs::set_permissions(&dest, perms)?;
    }

    let res = PromoteResult {
        id: id.clone(),
        title: note_title,
        confidence,
        evidence: rewritten_evidence,
        path: dest.display().to_string(),
    };
    let table = format!("Promoted {} ({}) -> {}", res.id, res.confidence, res.path);
    render_success(&res, Some(table), output)
}

fn fnv1a_64_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn quote_yaml(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

fn unquote_yaml(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        serde_json::from_str::<String>(trimmed).unwrap_or_else(|_| trimmed.to_owned())
    } else if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn parse_frontmatter(content: &str) -> Result<(NoteFrontmatter, String), String> {
    let normalized = content.replace("\r\n", "\n");
    let rest = normalized
        .strip_prefix("---\n")
        .ok_or_else(|| "missing opening YAML frontmatter '---'".to_owned())?;
    let (yaml, body) = if let Some((y, b)) = rest.split_once("\n---\n") {
        (y, b)
    } else if let Some(y) = rest.strip_suffix("\n---") {
        (y, "")
    } else if rest == "---" {
        ("", "")
    } else {
        return Err("missing closing YAML frontmatter '---'".to_owned());
    };

    let mut id = None;
    let mut title = None;
    let mut confidence = None;
    let mut evidence = Vec::new();
    let mut created_at = None;
    let mut hypothesis_reason = None;
    let mut authored_by = None;
    let mut verified_by = None;
    let mut content_sha = None;
    let mut in_evidence = false;

    for line in yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if in_evidence && trimmed.starts_with("- ") {
            evidence.push(unquote_yaml(&trimmed[2..]));
            continue;
        }
        in_evidence = false;
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "id" => id = Some(unquote_yaml(val)),
            "title" => title = Some(unquote_yaml(val)),
            "confidence" => {
                confidence = match unquote_yaml(val).as_str() {
                    "verified" => Some(Confidence::Verified),
                    "hypothesis" => Some(Confidence::Hypothesis),
                    other => return Err(format!("invalid confidence: {other}")),
                };
            }
            "evidence" => {
                if val.starts_with('[') && val.ends_with(']') {
                    let inner = &val[1..val.len() - 1];
                    evidence = inner
                        .split(',')
                        .map(|s| unquote_yaml(s.trim()))
                        .filter(|s| !s.is_empty())
                        .collect();
                } else {
                    in_evidence = true;
                }
            }
            "created_at" => created_at = Some(unquote_yaml(val)),
            "hypothesis_reason" | "reason" => hypothesis_reason = Some(unquote_yaml(val)),
            "authored_by" => authored_by = Some(unquote_yaml(val)),
            "verified_by" => verified_by = Some(unquote_yaml(val)),
            "content_sha" => content_sha = Some(unquote_yaml(val)),
            _ => {}
        }
    }

    Ok((
        NoteFrontmatter {
            id: id.ok_or_else(|| "missing frontmatter field: id".to_owned())?,
            title: title.ok_or_else(|| "missing frontmatter field: title".to_owned())?,
            confidence: confidence
                .ok_or_else(|| "missing frontmatter field: confidence".to_owned())?,
            evidence,
            created_at: created_at
                .ok_or_else(|| "missing frontmatter field: created_at".to_owned())?,
            hypothesis_reason,
            authored_by,
            verified_by,
            content_sha,
        },
        body.trim_start_matches('\n').to_owned(),
    ))
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|s| s.to_str())
            && name.contains(".sync-conflict-")
        {
            continue;
        }
        if path.is_dir() {
            collect_md_files(&path, out)?;
        } else if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("md") {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_sync_conflicts(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_sync_conflicts(&path, out)?;
        } else if let Some(name) = path.file_name().and_then(|s| s.to_str())
            && name.contains(".sync-conflict-")
        {
            out.push(path);
        }
    }
    Ok(())
}

fn cmd_search(
    paths: &StorePaths,
    query: &str,
    include_hypotheses: bool,
    limit: usize,
    output: &OutputArgs,
) -> Result<(), AppError> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if terms.is_empty() {
        return Err(AppError::usage("search query cannot be empty"));
    }

    let search_dirs = [
        paths.store_root.join("knowledge/distilled"),
        paths.store_root.join("knowledge/wiki"),
        paths.store_root.join("knowledge/episodes"),
    ];
    let mut files = Vec::new();
    for dir in &search_dirs {
        collect_md_files(dir, &mut files)?;
    }

    let mut hits = Vec::new();
    for path in files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok((fm, body)) = parse_frontmatter(&content) else {
            continue;
        };
        if fm.confidence == Confidence::Hypothesis && !include_hypotheses {
            continue;
        }
        let haystack = format!("{}\n{}", fm.title, body).to_lowercase();
        let mut score = 0usize;
        for term in &terms {
            score += haystack.matches(term.as_str()).count();
        }
        if score == 0 {
            continue;
        }
        let snippet = body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or(&fm.title)
            .trim()
            .chars()
            .take(120)
            .collect::<String>();
        hits.push(SearchHit {
            scope: "global".to_owned(),
            id: fm.id,
            confidence: fm.confidence,
            path: path.display().to_string(),
            snippet,
            score,
        });
    }

    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    hits.truncate(limit);

    let rows: Vec<Vec<String>> = hits
        .iter()
        .map(|h| {
            vec![
                h.id.clone(),
                h.confidence.to_string(),
                h.score.to_string(),
                h.snippet.clone(),
            ]
        })
        .collect();
    let table = ui::table(&["ID", "CONFIDENCE", "SCORE", "SNIPPET"], &rows);
    render_success(&hits, Some(table), output)
}

#[derive(Serialize)]
struct NoteDetail {
    id: String,
    title: String,
    confidence: Confidence,
    evidence: Vec<String>,
    created_at: String,
    path: String,
    content: String,
}

fn cmd_get(paths: &StorePaths, id_or_path: &str, output: &OutputArgs) -> Result<(), AppError> {
    let candidate = PathBuf::from(id_or_path);
    let resolved = if candidate.is_file() {
        Some(candidate)
    } else {
        let mut files = Vec::new();
        collect_md_files(&paths.knowledge_dir(), &mut files)?;
        files.into_iter().find(|p| {
            p.file_stem().and_then(|s| s.to_str()) == Some(id_or_path)
                || fs::read_to_string(p)
                    .ok()
                    .and_then(|c| parse_frontmatter(&c).ok())
                    .is_some_and(|(fm, _)| fm.id == id_or_path)
        })
    };

    let Some(path) = resolved else {
        return Err(AppError::not_found(format!(
            "knowledge note not found: {id_or_path}"
        )));
    };
    let content = fs::read_to_string(&path)?;
    let (fm, _) = parse_frontmatter(&content).map_err(AppError::general)?;
    let detail = NoteDetail {
        id: fm.id,
        title: fm.title,
        confidence: fm.confidence,
        evidence: fm.evidence,
        created_at: fm.created_at,
        path: path.display().to_string(),
        content: content.clone(),
    };
    render_success(&detail, Some(content), output)
}

#[derive(Serialize)]
struct ValidateResult {
    valid: bool,
    notes_checked: usize,
    todos_checked: usize,
    sync_conflicts: Vec<String>,
    errors: Vec<String>,
}

fn cmd_validate(paths: &StorePaths, output: &OutputArgs) -> Result<(), AppError> {
    let mut conflicts = Vec::new();
    collect_sync_conflicts(&paths.store_root, &mut conflicts)?;
    let conflict_strs: Vec<String> = conflicts.iter().map(|p| p.display().to_string()).collect();

    let mut errors = Vec::new();
    let mut files = Vec::new();
    collect_md_files(&paths.knowledge_dir(), &mut files)?;
    for path in &files {
        match fs::read_to_string(path) {
            Ok(content) => match parse_frontmatter(&content) {
                Ok((fm, _)) => {
                    if fm.confidence == Confidence::Verified && fm.evidence.is_empty() {
                        errors.push(format!(
                            "{}: verified note has empty evidence",
                            path.display()
                        ));
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            },
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }

    let todos_checked = match read_todos_lenient(&paths.todos_path()) {
        Ok((todos, bad_lines)) => {
            errors.extend(bad_lines);
            todos.len()
        }
        Err(e) => {
            errors.push(e.message);
            0
        }
    };

    if !conflict_strs.is_empty() || !errors.is_empty() {
        let mut parts = Vec::new();
        if !conflict_strs.is_empty() {
            parts.push(format!(
                "sync-conflict files found: {}",
                conflict_strs.join(", ")
            ));
        }
        if !errors.is_empty() {
            parts.push(format!("validation failed: {}", errors.join("; ")));
        }
        let msg = parts.join("; ");
        if !conflict_strs.is_empty() {
            return Err(AppError::conflict(msg));
        }
        return Err(AppError::general(msg));
    }

    let res = ValidateResult {
        valid: true,
        notes_checked: files.len(),
        todos_checked,
        sync_conflicts: conflict_strs,
        errors,
    };
    let rows = vec![
        vec!["valid".to_owned(), res.valid.to_string()],
        vec!["notes_checked".to_owned(), res.notes_checked.to_string()],
        vec!["todos_checked".to_owned(), res.todos_checked.to_string()],
        vec!["sync_conflicts".to_owned(), "0".to_owned()],
    ];
    let table = ui::table(&["CHECK", "VALUE"], &rows);
    render_success(&res, Some(table), output)
}

#[derive(Serialize)]
struct AuditResult {
    sync_conflicts: Vec<String>,
    missing_evidence: Vec<String>,
    unreadable_notes: Vec<String>,
    hypothesis_count: usize,
    verified_count: usize,
}

fn cmd_audit(paths: &StorePaths, output: &OutputArgs) -> Result<(), AppError> {
    let mut conflicts = Vec::new();
    collect_sync_conflicts(&paths.store_root, &mut conflicts)?;
    let sync_conflicts: Vec<String> = conflicts.iter().map(|p| p.display().to_string()).collect();

    let mut files = Vec::new();
    collect_md_files(&paths.knowledge_dir(), &mut files)?;
    let mut missing_evidence = Vec::new();
    let mut unreadable_notes = Vec::new();
    let mut hypothesis_count = 0usize;
    let mut verified_count = 0usize;

    for path in files {
        let Ok(content) = fs::read_to_string(&path) else {
            unreadable_notes.push(path.display().to_string());
            continue;
        };
        let Ok((fm, _)) = parse_frontmatter(&content) else {
            unreadable_notes.push(path.display().to_string());
            continue;
        };
        match fm.confidence {
            Confidence::Hypothesis => hypothesis_count += 1,
            Confidence::Verified => {
                verified_count += 1;
                if fm.evidence.is_empty() {
                    missing_evidence.push(path.display().to_string());
                }
            }
        }
    }

    let res = AuditResult {
        sync_conflicts,
        missing_evidence,
        unreadable_notes,
        hypothesis_count,
        verified_count,
    };
    let rows = vec![
        vec!["verified".to_owned(), res.verified_count.to_string()],
        vec!["hypotheses".to_owned(), res.hypothesis_count.to_string()],
        vec![
            "missing_evidence".to_owned(),
            res.missing_evidence.len().to_string(),
        ],
        vec![
            "unreadable_notes".to_owned(),
            res.unreadable_notes.len().to_string(),
        ],
        vec![
            "sync_conflicts".to_owned(),
            res.sync_conflicts.len().to_string(),
        ],
    ];
    let table = ui::table(&["METRIC", "COUNT"], &rows);
    render_success(&res, Some(table), output)
}

#[derive(Serialize)]
struct DoctorResult {
    healthy: bool,
    store_root: String,
    state_root: String,
    missing: Vec<String>,
    issues: Vec<String>,
}

fn cmd_doctor(paths: &StorePaths, output: &OutputArgs) -> Result<(), AppError> {
    let required_dirs = [
        paths.store_root.clone(),
        paths.state_root.clone(),
        paths.locks_dir(),
        paths.knowledge_dir(),
        paths.distilled_dir(),
        paths.scratchpad_dir(),
        paths.jobs_dir(),
        paths.overflow_dir(),
        paths.evidence_dir(),
        paths.logs_dir(),
    ];
    let stignore_path = paths.store_root.join(".stignore");
    let required_files = [paths.store_root.join("humus.toml"), stignore_path.clone()];

    let mut missing = Vec::new();
    for dir in &required_dirs {
        if !dir.is_dir() {
            missing.push(dir.display().to_string());
        }
    }
    for file in &required_files {
        if !file.is_file() {
            missing.push(file.display().to_string());
        }
    }

    let mut issues = Vec::new();
    if stignore_path.is_file() {
        let stignore = fs::read_to_string(&stignore_path).unwrap_or_default();
        if stignore.trim().is_empty() {
            issues.push(".stignore is empty".to_owned());
        }
    }

    if paths.locks_dir().is_dir() {
        let probe_path = paths.locks_dir().join("doctor.probe");
        match FileLock::acquire(&probe_path, LockMode::Exclusive, Duration::from_millis(0)) {
            Ok(lock) => drop(lock),
            Err(e) => issues.push(format!("lock probe failed: {e}")),
        }
        let _ = fs::remove_file(&probe_path);
    }

    if let Ok((_, bad_lines)) = read_todos_lenient(&paths.todos_path()) {
        for err in bad_lines {
            issues.push(format!("todos.jsonl: {err}"));
        }
    }

    let healthy = missing.is_empty() && issues.is_empty();
    let res = DoctorResult {
        healthy,
        store_root: paths.store_root.display().to_string(),
        state_root: paths.state_root.display().to_string(),
        missing: missing.clone(),
        issues: issues.clone(),
    };

    if !healthy {
        let diag = serde_json::to_string(&res)
            .unwrap_or_else(|_| format!("missing={:?}, issues={:?}", missing, issues));
        return Err(AppError::general(format!("doctor failed: {diag}")));
    }

    let rows = vec![
        vec!["healthy".to_owned(), res.healthy.to_string()],
        vec!["store_root".to_owned(), res.store_root.clone()],
        vec!["state_root".to_owned(), res.state_root.clone()],
        vec!["lock_probe".to_owned(), "ok".to_owned()],
    ];
    let table = ui::table(&["CHECK", "STATUS"], &rows);
    render_success(&res, Some(table), output)
}

#[derive(Serialize)]
struct StatusResult {
    store_root: String,
    state_root: String,
    initialized: bool,
    todos_open: usize,
    todos_total: usize,
    scratchpads: usize,
    notes_verified: usize,
    notes_hypothesis: usize,
    sync_conflicts: usize,
}

fn cmd_status(paths: &StorePaths, output: &OutputArgs) -> Result<(), AppError> {
    let initialized = paths.store_root.join("humus.toml").is_file();
    let (todos, _) = read_todos_lenient(&paths.todos_path())?;
    let todos_total = todos.len();
    let todos_open = todos
        .iter()
        .filter(|t| t.status == TodoStatus::Open)
        .count();

    let mut scratchpads = 0usize;
    if paths.scratchpad_dir().is_dir() {
        for entry in fs::read_dir(paths.scratchpad_dir())? {
            let path = entry?.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("md") {
                scratchpads += 1;
            }
        }
    }

    let mut files = Vec::new();
    collect_md_files(&paths.knowledge_dir(), &mut files)?;
    let mut notes_verified = 0usize;
    let mut notes_hypothesis = 0usize;
    for path in files {
        if let Ok(content) = fs::read_to_string(&path)
            && let Ok((fm, _)) = parse_frontmatter(&content)
        {
            match fm.confidence {
                Confidence::Verified => notes_verified += 1,
                Confidence::Hypothesis => notes_hypothesis += 1,
            }
        }
    }

    let mut conflicts = Vec::new();
    collect_sync_conflicts(&paths.store_root, &mut conflicts)?;

    let res = StatusResult {
        store_root: paths.store_root.display().to_string(),
        state_root: paths.state_root.display().to_string(),
        initialized,
        todos_open,
        todos_total,
        scratchpads,
        notes_verified,
        notes_hypothesis,
        sync_conflicts: conflicts.len(),
    };
    let rows = vec![
        vec!["store_root".to_owned(), res.store_root.clone()],
        vec!["state_root".to_owned(), res.state_root.clone()],
        vec!["initialized".to_owned(), res.initialized.to_string()],
        vec![
            "todos".to_owned(),
            format!("{} open / {} total", res.todos_open, res.todos_total),
        ],
        vec!["scratchpads".to_owned(), res.scratchpads.to_string()],
        vec!["notes_verified".to_owned(), res.notes_verified.to_string()],
        vec![
            "notes_hypothesis".to_owned(),
            res.notes_hypothesis.to_string(),
        ],
        vec!["sync_conflicts".to_owned(), res.sync_conflicts.to_string()],
    ];
    let table = ui::table(&["FIELD", "VALUE"], &rows);
    render_success(&res, Some(table), output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhizome::output::OutputArgs;
    use tempfile::TempDir;

    fn test_paths() -> (TempDir, TempDir, StorePaths) {
        let store_dir = TempDir::new().unwrap();
        let state_dir = TempDir::new().unwrap();
        let paths = StorePaths {
            store_root: store_dir.path().to_path_buf(),
            state_root: state_dir.path().to_path_buf(),
        };
        (store_dir, state_dir, paths)
    }

    #[test]
    fn xdg_state_home_split_places_host_local_dirs_in_state_root() {
        let (_store_dir, _state_dir, paths) = test_paths();
        let out = OutputArgs::default();
        cmd_init(&paths, &out).unwrap();

        assert!(paths.scratchpad_dir().starts_with(&paths.state_root));
        assert!(paths.jobs_dir().starts_with(&paths.state_root));
        assert!(paths.overflow_dir().starts_with(&paths.state_root));
        assert!(paths.evidence_dir().starts_with(&paths.state_root));
        assert!(paths.logs_dir().starts_with(&paths.state_root));
        assert!(paths.locks_dir().starts_with(&paths.state_root));

        assert!(paths.knowledge_dir().starts_with(&paths.store_root));
        assert!(paths.todos_path().starts_with(&paths.store_root));
        assert!(paths.scratchpad_dir().is_dir());
        assert!(paths.jobs_dir().is_dir());
        assert!(paths.overflow_dir().is_dir());
        assert!(paths.evidence_dir().is_dir());
        assert!(paths.logs_dir().is_dir());
        assert!(paths.locks_dir().is_dir());
    }

    #[test]
    fn todo_lenient_recovery_and_shared_lock() {
        let (_store_dir, _state_dir, paths) = test_paths();
        let out = OutputArgs::default();
        cmd_init(&paths, &out).unwrap();

        // Write one valid todo and one corrupt line
        let valid = GlobalTodo {
            id: "todo-1".to_owned(),
            text: "valid item".to_owned(),
            status: TodoStatus::Open,
            scope: None,
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let content = format!("{}\n{{not valid json\n", serde_json::to_string(&valid).unwrap());
        atomic_write(&paths.todos_path(), content.as_bytes()).unwrap();

        // Shared lock read + lenient recovery should succeed
        let (todos, errors) = paths
            .with_todos_lock_shared(|| {
                read_todos_lenient(&paths.todos_path()).map_err(|e| anyhow::anyhow!(e.message))
            })
            .unwrap();
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].id, "todo-1");
        assert_eq!(errors.len(), 1);

        // `todo list` should not abort on corrupt line, while `todo done` refuses to overwrite
        cmd_todo(
            &paths,
            TodoAction::List {
                all: false,
                scope: None,
            },
            &out,
        )
        .unwrap();
        assert!(cmd_todo(
            &paths,
            TodoAction::Done {
                id: "todo-1".to_owned(),
            },
            &out,
        )
        .is_err());
    }

    #[test]
    fn promote_frontmatter_and_file_excerpt_copy() {
        let (_store_dir, _state_dir, paths) = test_paths();
        let out = OutputArgs::default();
        cmd_init(&paths, &out).unwrap();

        let scratch_path = paths.scratchpad_dir().join("my-note.md");
        atomic_write(&scratch_path, b"# My Note\n\nSome distilled insight.\n").unwrap();

        // Create a >64KB evidence file
        let ev_dir = TempDir::new().unwrap();
        let ev_file = ev_dir.path().join("trace.log");
        let big_data = vec![b'x'; 70_000];
        fs::write(&ev_file, &big_data).unwrap();

        cmd_promote(
            &paths,
            "my-note",
            vec![format!("file:{}", ev_file.display())],
            None,
            false,
            None,
            &out,
        )
        .unwrap();

        let mut notes = Vec::new();
        collect_md_files(&paths.distilled_dir(), &mut notes).unwrap();
        assert_eq!(notes.len(), 1);
        let raw = fs::read_to_string(&notes[0]).unwrap();
        let (fm, _) = parse_frontmatter(&raw).unwrap();
        assert_eq!(fm.confidence, Confidence::Verified);
        assert!(fm.authored_by.is_some());
        assert!(fm.verified_by.is_some());
        assert!(fm.content_sha.is_some());
        assert_eq!(fm.evidence.len(), 1);
        assert!(fm.evidence[0].starts_with(&format!("store:evidence/{}/00-trace.log", fm.id)));

        let copied = paths
            .knowledge_dir()
            .join("evidence")
            .join(&fm.id)
            .join("00-trace.log");
        assert!(copied.is_file());
        let copied_bytes = fs::read(&copied).unwrap();
        assert!(copied_bytes.len() > 65_536);
        assert!(String::from_utf8_lossy(&copied_bytes[65_536..]).contains("[truncated:"));
    }
}
