use crate::cli::{Cli, Command, ScratchAction, TodoAction};
use crate::models::{
    Confidence, GlobalTodo, NoteFrontmatter, SearchHit, TodoStatus, next_id, now_utc_rfc3339,
};
use crate::store::{StorePaths, atomic_write};
use clap::CommandFactory;
use rhizome::capabilities::{format_capabilities, from_clap};
use rhizome::completions::generate_completions;
use rhizome::output::{Envelope, ExitCode, OutputArgs, OutputMode};
use rhizome::ui;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct AppError {
    pub code: ExitCode,
    pub err_name: &'static str,
    pub message: String,
}

impl AppError {
    pub fn usage(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::Usage,
            err_name: "USAGE",
            message: msg.into(),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::NotFound,
            err_name: "NOT_FOUND",
            message: msg.into(),
        }
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::Conflict,
            err_name: "CONFLICT",
            message: msg.into(),
        }
    }

    pub fn general(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::General,
            err_name: "ERROR",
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

pub fn render_success<T: Serialize>(
    data: &T,
    table_text: Option<String>,
    output: &OutputArgs,
) -> Result<(), AppError> {
    let mode = output.resolve();
    match mode {
        OutputMode::Table => {
            if !output.quiet {
                if let Some(text) = table_text {
                    println!("{text}");
                } else {
                    let json = Envelope::success(data)
                        .to_json()
                        .map_err(|e| AppError::general(e.to_string()))?;
                    println!("{json}");
                }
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
            let cmd = Cli::command();
            let schema = from_clap("humus", &cmd);
            let mode = output.resolve();
            if mode == OutputMode::Table {
                if !output.quiet {
                    let text = format_capabilities(&schema, mode)
                        .map_err(|e| AppError::general(e.to_string()))?;
                    println!("{text}");
                }
            } else {
                let serialized = Envelope::success(&schema)
                    .serialize(mode)
                    .map_err(|e| AppError::general(e.to_string()))?;
                println!("{serialized}");
            }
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
        paths.locks_dir(),
        paths.store_root.join("knowledge/distilled"),
        paths.store_root.join("knowledge/wiki"),
        paths.store_root.join("knowledge/episodes"),
        paths.store_root.join("knowledge/evidence"),
        paths.store_root.join("state/scratchpad"),
        paths.store_root.join("state/jobs"),
        paths.store_root.join("state/overflow"),
        paths.store_root.join("state/evidence"),
        paths.store_root.join("state/logs"),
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
    let table = format!(
        "Initialized humus store at {}\nState root: {}",
        res.store_root, res.state_root
    );
    render_success(&res, Some(table), output)
}

fn read_todos(path: &Path) -> Result<Vec<GlobalTodo>, AppError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)?;
    let mut todos = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let todo: GlobalTodo = serde_json::from_str(trimmed).map_err(|e| {
            AppError::general(format!("invalid todo at line {}: {}", idx + 1, e))
        })?;
        todos.push(todo);
    }
    Ok(todos)
}

fn write_todos(path: &Path, todos: &[GlobalTodo]) -> Result<(), AppError> {
    let mut buf = String::new();
    for todo in todos {
        let line = serde_json::to_string(todo).map_err(|e| AppError::general(e.to_string()))?;
        buf.push_str(&line);
        buf.push('\n');
    }
    atomic_write(path, buf.as_bytes())?;
    Ok(())
}

fn cmd_todo(paths: &StorePaths, action: TodoAction, output: &OutputArgs) -> Result<(), AppError> {
    match action {
        TodoAction::Add { text, scope } => {
            if text.trim().is_empty() {
                return Err(AppError::usage("todo text cannot be empty"));
            }
            let todo = paths.with_todos_lock(|| {
                let mut todos = read_todos(&paths.todos_path())
                    .map_err(|e| anyhow::anyhow!(e.message))?;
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
            let todos = read_todos(&paths.todos_path())?;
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
        let mut todos =
            read_todos(&paths.todos_path()).map_err(|e| anyhow::anyhow!(e.message))?;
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

fn resolve_scratch_path(paths: &StorePaths, name: &str) -> PathBuf {
    let direct = PathBuf::from(name);
    if direct.is_absolute() || direct.exists() {
        return direct;
    }
    let file_name = if name.ends_with(".md") {
        name.to_owned()
    } else {
        format!("{name}.md")
    };
    paths.scratchpad_dir().join(file_name)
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
            if path.exists() {
                return Err(AppError::conflict(format!(
                    "scratchpad already exists: {}",
                    path.display()
                )));
            }
            let body = format!("# {name}\n\n");
            atomic_write(&path, body.as_bytes())?;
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
            let path = resolve_scratch_path(paths, &name);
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

    let scratch_path = resolve_scratch_path(paths, scratch);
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

    let mut fm = String::new();
    fm.push_str("---\n");
    fm.push_str(&format!("id: {id}\n"));
    fm.push_str(&format!("title: {}\n", quote_yaml(&note_title)));
    fm.push_str(&format!("confidence: {confidence}\n"));
    fm.push_str("evidence:\n");
    for ev in &evidence {
        fm.push_str(&format!("  - {}\n", quote_yaml(ev)));
    }
    fm.push_str(&format!("created_at: {created_at}\n"));
    if let Some(r) = &reason {
        fm.push_str(&format!("reason: {}\n", quote_yaml(r)));
    }
    fm.push_str("---\n\n");
    fm.push_str(&body);

    let dest = paths.distilled_dir().join(format!("{id}.md"));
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
        evidence,
        path: dest.display().to_string(),
    };
    let table = format!("Promoted {} ({}) -> {}", res.id, res.confidence, res.path);
    render_success(&res, Some(table), output)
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
    let rest = content
        .strip_prefix("---\n")
        .ok_or_else(|| "missing opening YAML frontmatter '---'".to_owned())?;
    let (yaml, body) = rest
        .split_once("\n---\n")
        .ok_or_else(|| "missing closing YAML frontmatter '---'".to_owned())?;

    let mut id = None;
    let mut title = None;
    let mut confidence = None;
    let mut evidence = Vec::new();
    let mut created_at = None;
    let mut reason = None;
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
                if val == "[]" {
                    evidence.clear();
                } else {
                    in_evidence = true;
                }
            }
            "created_at" => created_at = Some(unquote_yaml(val)),
            "reason" => reason = Some(unquote_yaml(val)),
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
            reason,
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
            Ok(content) => {
                if let Err(e) = parse_frontmatter(&content) {
                    errors.push(format!("{}: {e}", path.display()));
                }
            }
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }

    let todos_checked = match read_todos(&paths.todos_path()) {
        Ok(todos) => todos.len(),
        Err(e) => {
            errors.push(e.message);
            0
        }
    };

    if !conflict_strs.is_empty() {
        return Err(AppError::conflict(format!(
            "sync-conflict files found: {}",
            conflict_strs.join(", ")
        )));
    }
    if !errors.is_empty() {
        return Err(AppError::general(format!(
            "validation failed: {}",
            errors.join("; ")
        )));
    }

    let res = ValidateResult {
        valid: true,
        notes_checked: files.len(),
        todos_checked,
        sync_conflicts: conflict_strs,
        errors,
    };
    let table = format!(
        "Valid: {} notes, {} todos, 0 sync conflicts",
        res.notes_checked, res.todos_checked
    );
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
    let table = format!(
        "Audit: {} verified, {} hypotheses, {} missing evidence, {} unreadable, {} sync conflicts",
        res.verified_count,
        res.hypothesis_count,
        res.missing_evidence.len(),
        res.unreadable_notes.len(),
        res.sync_conflicts.len()
    );
    render_success(&res, Some(table), output)
}

#[derive(Serialize)]
struct DoctorResult {
    healthy: bool,
    store_root: String,
    state_root: String,
    missing: Vec<String>,
}

fn cmd_doctor(paths: &StorePaths, output: &OutputArgs) -> Result<(), AppError> {
    let required_dirs = [
        paths.store_root.clone(),
        paths.locks_dir(),
        paths.knowledge_dir(),
        paths.distilled_dir(),
        paths.scratchpad_dir(),
    ];
    let required_files = [
        paths.store_root.join("humus.toml"),
        paths.store_root.join(".stignore"),
    ];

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

    let healthy = missing.is_empty();
    let res = DoctorResult {
        healthy,
        store_root: paths.store_root.display().to_string(),
        state_root: paths.state_root.display().to_string(),
        missing: missing.clone(),
    };

    if !healthy {
        return Err(AppError::general(format!(
            "doctor found missing paths: {}",
            missing.join(", ")
        )));
    }

    let table = format!("Doctor OK: {}", res.store_root);
    render_success(&res, Some(table), output)
}
