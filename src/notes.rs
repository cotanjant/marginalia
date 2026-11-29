use anyhow::{Context, Result};
use serde::Serialize;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Metadata for a markdown note inside the configured notes folder.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NoteMeta {
    pub id: String,
    pub title: String,
    pub size: u64,
    pub mtime_secs: i64,
    pub content_hash: String,
}

/// Full contents and extracted headings of a single markdown note.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NoteDocument {
    pub id: String,
    pub title: String,
    pub content: String,
    pub headings: Vec<String>,
    pub content_hash: String,
}

/// Errors returned when validating, reading, or writing notes within the sandbox.
#[derive(Debug)]
pub enum NoteError {
    InvalidPath(String),
    NotFound(String),
    Conflict(String),
    AlreadyExists(String),
    Internal(anyhow::Error),
}

impl fmt::Display for NoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoteError::InvalidPath(msg) => write!(f, "{msg}"),
            NoteError::NotFound(msg) => write!(f, "{msg}"),
            NoteError::Conflict(msg) => write!(f, "{msg}"),
            NoteError::AlreadyExists(msg) => write!(f, "{msg}"),
            NoteError::Internal(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for NoteError {}

impl From<anyhow::Error> for NoteError {
    fn from(err: anyhow::Error) -> Self {
        NoteError::Internal(err)
    }
}

/// Validate that `path` exists, is a directory, and return its canonical path.
pub fn validate_notes_dir(path: &Path) -> Result<PathBuf, NoteError> {
    let meta = std::fs::metadata(path).map_err(|_| {
        NoteError::InvalidPath(format!("notes folder does not exist: {}", path.display()))
    })?;
    if !meta.is_dir() {
        return Err(NoteError::InvalidPath(format!(
            "notes path is not a directory: {}",
            path.display()
        )));
    }
    std::fs::canonicalize(path)
        .with_context(|| format!("failed to canonicalize {}", path.display()))
        .map_err(NoteError::Internal)
}

/// Check whether a path has a `.md` extension (case-insensitive).
fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

/// Validate basic syntax of a relative `.md` note ID and return its normal path components.
fn validate_note_components(note_id: &str) -> Result<(&str, Vec<std::ffi::OsString>), NoteError> {
    let trimmed = note_id.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
    {
        return Err(NoteError::InvalidPath(
            "invalid note path: must be a relative .md path".to_string(),
        ));
    }

    let rel = Path::new(trimmed);
    if !is_markdown_file(rel) {
        return Err(NoteError::InvalidPath(
            "only .md note files are accessible".to_string(),
        ));
    }

    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                if part.to_str().is_some_and(|s| s.starts_with('.')) {
                    return Err(NoteError::InvalidPath(
                        "hidden files and directories are not accessible".to_string(),
                    ));
                }
                parts.push(part.to_os_string());
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) | Component::CurDir => {
                return Err(NoteError::InvalidPath(
                    "path traversal is not allowed".to_string(),
                ));
            }
        }
    }

    if parts.is_empty() {
        return Err(NoteError::InvalidPath("empty note path".to_string()));
    }
    Ok((trimmed, parts))
}

/// Resolve `note_id` strictly inside `root`, rejecting traversal, non-`.md` files, and symlinks.
pub fn resolve_note_path(root: &Path, note_id: &str) -> Result<PathBuf, NoteError> {
    let (trimmed, parts) = validate_note_components(note_id)?;
    let canonical_root = validate_notes_dir(root)?;

    let mut cur = canonical_root.clone();
    for part in parts {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(NoteError::InvalidPath(
                        "symlinks are rejected inside notes folder".to_string(),
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(NoteError::NotFound(format!("note not found: {trimmed}")));
            }
            Err(e) => {
                return Err(NoteError::Internal(anyhow::Error::new(e)));
            }
        }
    }

    let canonical_file = std::fs::canonicalize(&cur).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            NoteError::NotFound(format!("note not found: {trimmed}"))
        } else {
            NoteError::Internal(anyhow::Error::new(e))
        }
    })?;

    if !canonical_file.starts_with(&canonical_root) {
        return Err(NoteError::InvalidPath(
            "resolved path escapes notes folder".to_string(),
        ));
    }

    let meta = std::fs::metadata(&canonical_file).map_err(|e| NoteError::Internal(e.into()))?;
    if !meta.is_file() {
        return Err(NoteError::InvalidPath(format!(
            "note path is not a file: {trimmed}"
        )));
    }

    Ok(canonical_file)
}

/// Resolve a writable `.md` path inside `root`, checking every segment for symlinks and optionally creating missing parent folders.
pub fn resolve_writable_note_path(
    root: &Path,
    note_id: &str,
    create_parents: bool,
) -> Result<PathBuf, NoteError> {
    let (trimmed, mut parts) = validate_note_components(note_id)?;
    let file_name = parts
        .pop()
        .ok_or_else(|| NoteError::InvalidPath("empty note path".to_string()))?;
    let canonical_root = validate_notes_dir(root)?;

    let mut cur = canonical_root.clone();
    for dir_part in parts {
        cur.push(dir_part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(NoteError::InvalidPath(
                        "symlinks are rejected inside notes folder".to_string(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(NoteError::InvalidPath(format!(
                        "parent path is not a directory: {}",
                        cur.display()
                    )));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if create_parents {
                    std::fs::create_dir(&cur).map_err(|err| NoteError::Internal(err.into()))?;
                } else {
                    return Err(NoteError::NotFound(format!("note not found: {trimmed}")));
                }
            }
            Err(e) => return Err(NoteError::Internal(e.into())),
        }
    }

    let canonical_parent = std::fs::canonicalize(&cur).map_err(|e| NoteError::Internal(e.into()))?;
    if !canonical_parent.starts_with(&canonical_root) {
        return Err(NoteError::InvalidPath(
            "resolved parent escapes notes folder".to_string(),
        ));
    }

    let target = canonical_parent.join(file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err(NoteError::InvalidPath(
                "symlinks are rejected inside notes folder".to_string(),
            ));
        }
        if meta.is_dir() {
            return Err(NoteError::InvalidPath(format!(
                "note path is a directory: {trimmed}"
            )));
        }
    }

    Ok(target)
}

/// Compute a deterministic 64-bit FNV-1a hex digest for change detection.
pub fn content_hash_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Extract headings outside fenced code blocks and determine the note title.
pub fn extract_title_and_headings(note_id: &str, markdown: &str) -> (String, Vec<String>) {
    let mut headings = Vec::new();
    let mut first_h1: Option<String> = None;
    let mut fence_char: Option<char> = None;

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if let Some(ch) = fence_char {
            if trimmed.starts_with(&ch.to_string().repeat(3)) {
                fence_char = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence_char = Some('`');
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence_char = Some('~');
            continue;
        }

        if let Some((level, text)) = parse_atx_heading(trimmed) {
            if level == 1 && first_h1.is_none() {
                first_h1 = Some(text.to_string());
            }
            headings.push(text.to_string());
        }
    }

    let fallback = Path::new(note_id)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(note_id)
        .to_string();

    (first_h1.unwrap_or(fallback), headings)
}

/// Parse an ATX markdown heading (`# Title` .. `###### Title`), ignoring `#tags`.
pub(crate) fn parse_atx_heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        None
    } else {
        Some((hashes, title))
    }
}

/// List all non-hidden, non-symlink `.md` notes recursively under `root`, sorted by `id`.
pub fn list_notes(root: &Path) -> Result<Vec<NoteMeta>, NoteError> {
    let canonical_root = validate_notes_dir(root)?;
    let mut out = Vec::new();
    collect_notes(&canonical_root, &canonical_root, &mut out)?;
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn collect_notes(
    root: &Path,
    dir: &Path,
    out: &mut Vec<NoteMeta>,
) -> Result<(), NoteError> {
    let entries = std::fs::read_dir(dir).map_err(|e| NoteError::Internal(e.into()))?;
    for entry in entries {
        let entry = entry.map_err(|e| NoteError::Internal(e.into()))?;
        let name = entry.file_name();
        if name.to_str().is_some_and(|s| s.starts_with('.')) {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| NoteError::Internal(e.into()))?;
        // Never follow symlinks inside the notes folder.
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_notes(root, &path, out)?;
        } else if meta.is_file() && is_markdown_file(&path) {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| NoteError::Internal(e.into()))?;
            let id = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&path).map_err(|e| NoteError::Internal(e.into()))?;
            let text = String::from_utf8_lossy(&bytes);
            let (title, _) = extract_title_and_headings(&id, &text);
            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);

            out.push(NoteMeta {
                id,
                title,
                size: meta.len(),
                mtime_secs,
                content_hash: content_hash_hex(&bytes),
            });
        }
    }
    Ok(())
}

/// Read and parse a single note by relative `note_id` inside `root`.
pub fn read_note(root: &Path, note_id: &str) -> Result<NoteDocument, NoteError> {
    let path = resolve_note_path(root, note_id)?;
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read note {}", note_id))
        .map_err(NoteError::Internal)?;
    let normalized_id = note_id.trim().to_string();
    let (title, headings) = extract_title_and_headings(&normalized_id, &content);
    let content_hash = content_hash_hex(content.as_bytes());
    Ok(NoteDocument {
        id: normalized_id,
        title,
        content,
        headings,
        content_hash,
    })
}

fn atomic_write_file(target: &Path, content: &str) -> Result<(), NoteError> {
    let parent = target
        .parent()
        .ok_or_else(|| NoteError::InvalidPath("note has no parent directory".to_string()))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = parent.join(format!(".marginalia-tmp-{}-{nanos}", std::process::id()));
    std::fs::write(&tmp, content.as_bytes()).map_err(|e| NoteError::Internal(e.into()))?;
    if let Err(err) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(NoteError::Internal(err.into()));
    }
    Ok(())
}

/// Create a brand-new `.md` note inside `root`, failing if it already exists.
pub fn create_note(root: &Path, note_id: &str, content: &str) -> Result<NoteDocument, NoteError> {
    let target = resolve_writable_note_path(root, note_id, true)?;
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err(NoteError::AlreadyExists(format!(
            "note already exists: {}",
            note_id.trim()
        )));
    }
    atomic_write_file(&target, content)?;
    read_note(root, note_id)
}

/// Atomically overwrite an existing `.md` note inside `root`, checking `expected_hash` when provided.
pub fn write_note(
    root: &Path,
    note_id: &str,
    content: &str,
    expected_hash: Option<&str>,
) -> Result<NoteDocument, NoteError> {
    let target = resolve_note_path(root, note_id)?;
    if let Some(expected) = expected_hash {
        let current_bytes = std::fs::read(&target).map_err(|e| NoteError::Internal(e.into()))?;
        let current_hash = content_hash_hex(&current_bytes);
        if current_hash != expected {
            return Err(NoteError::Conflict(format!(
                "note '{}' was modified externally on disk",
                note_id.trim()
            )));
        }
    }
    atomic_write_file(&target, content)?;
    read_note(root, note_id)
}

/// Delete an existing `.md` note inside `root`.
pub fn delete_note(root: &Path, note_id: &str) -> Result<(), NoteError> {
    let target = resolve_note_path(root, note_id)?;
    std::fs::remove_file(&target).map_err(|e| NoteError::Internal(e.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "marginalia-notes-{}-{}",
            name,
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_reads_and_blocks_traversal_and_symlinks() {
        let base = temp_workspace("sandbox");
        let root = base.join("vault");
        let outside = base.join("outside.md");
        std::fs::create_dir_all(root.join("rust")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(&outside, "# Secret\nTop secret").unwrap();
        std::fs::write(root.join(".git/ignored.md"), "# Hidden").unwrap();
        std::fs::write(root.join("plain.txt"), "not markdown").unwrap();
        std::fs::write(
            root.join("rust/async.md"),
            "# Async Rust\n\n## Pinning\nPin keeps self-referential futures safe.\n",
        )
        .unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("escape.md")).unwrap();

        let notes = list_notes(&root).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, "rust/async.md");
        assert_eq!(notes[0].title, "Async Rust");

        let doc = read_note(&root, "rust/async.md").unwrap();
        assert_eq!(doc.headings, vec!["Async Rust", "Pinning"]);

        assert!(matches!(
            read_note(&root, "../outside.md"),
            Err(NoteError::InvalidPath(_))
        ));
        assert!(matches!(
            read_note(&root, "rust/../../outside.md"),
            Err(NoteError::InvalidPath(_))
        ));
        assert!(matches!(
            read_note(&root, "/etc/passwd"),
            Err(NoteError::InvalidPath(_))
        ));
        assert!(matches!(
            read_note(&root, "plain.txt"),
            Err(NoteError::InvalidPath(_))
        ));
        assert!(matches!(
            read_note(&root, "missing.md"),
            Err(NoteError::NotFound(_))
        ));

        #[cfg(unix)]
        assert!(matches!(
            read_note(&root, "escape.md"),
            Err(NoteError::InvalidPath(_))
        ));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_write_conflict_and_delete_respect_sandbox() {
        let base = temp_workspace("write-sandbox");
        let root = base.join("vault");
        let outside_dir = base.join("outside_dir");
        let outside_file = base.join("outside.md");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(&outside_file, "# Outside\nDo not touch").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside_file, root.join("sym_file.md")).unwrap();
            std::os::unix::fs::symlink(&outside_dir, root.join("sym_dir")).unwrap();
        }

        // Create root & nested note
        let created = create_note(&root, "nested/new.md", "# New\nFirst line").unwrap();
        assert_eq!(created.id, "nested/new.md");
        assert_eq!(created.title, "New");
        assert!(!created.content_hash.is_empty());

        // Duplicate fails with AlreadyExists
        assert!(matches!(
            create_note(&root, "nested/new.md", "# Dup"),
            Err(NoteError::AlreadyExists(_))
        ));

        // Update with matching expected_hash succeeds
        let updated = write_note(
            &root,
            "nested/new.md",
            "# Updated\nSecond line",
            Some(&created.content_hash),
        )
        .unwrap();
        assert_eq!(updated.title, "Updated");
        assert_ne!(updated.content_hash, created.content_hash);

        // Stale expected_hash triggers Conflict
        assert!(matches!(
            write_note(
                &root,
                "nested/new.md",
                "# Overwrite",
                Some(&created.content_hash)
            ),
            Err(NoteError::Conflict(_))
        ));

        // Delete removes file
        delete_note(&root, "nested/new.md").unwrap();
        assert!(matches!(
            read_note(&root, "nested/new.md"),
            Err(NoteError::NotFound(_))
        ));

        // Traversal / non-md / hidden / symlink writes & deletes are rejected
        assert!(matches!(
            create_note(&root, "../escape.md", "bad"),
            Err(NoteError::InvalidPath(_))
        ));
        assert!(matches!(
            create_note(&root, ".hidden.md", "bad"),
            Err(NoteError::InvalidPath(_))
        ));
        assert!(matches!(
            create_note(&root, "plain.txt", "bad"),
            Err(NoteError::InvalidPath(_))
        ));
        #[cfg(unix)]
        {
            assert!(matches!(
                write_note(&root, "sym_file.md", "bad", None),
                Err(NoteError::InvalidPath(_))
            ));
            assert!(matches!(
                delete_note(&root, "sym_file.md"),
                Err(NoteError::InvalidPath(_))
            ));
            assert!(matches!(
                create_note(&root, "sym_dir/evil.md", "bad"),
                Err(NoteError::InvalidPath(_))
            ));
            assert!(std::fs::read_to_string(&outside_file)
                .unwrap()
                .contains("Do not touch"));
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
