use crate::chunker::{Chunk, chunk_markdown};
use crate::notes::{self, NoteError};
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Summary returned after an incremental reindex run.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReindexReport {
    pub indexed: usize,
    pub skipped: usize,
    pub deleted: usize,
    pub total_chunks: usize,
}

/// Ranked chunk match returned by FTS5 / hybrid search.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SearchHit {
    pub note_id: String,
    pub heading: String,
    pub snippet: String,
    pub content: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileFingerprint {
    mtime_secs: i64,
    size: u64,
    content_hash: String,
}

/// Thread-safe SQLite + FTS5 index for markdown note chunks.
#[derive(Clone)]
pub struct NoteIndex {
    conn: Arc<Mutex<Connection>>,
}

impl NoteIndex {
    /// Open or create `<data_dir>/index.sqlite` and initialize schema.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        std::fs::create_dir_all(data_dir.as_ref())?;
        let db_path = data_dir.as_ref().join("index.sqlite");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("failed to open index db at {}", db_path.display()))?;
        Self::from_connection(conn)
    }

    /// Open an in-memory index (handy for unit tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS files (
                note_id TEXT PRIMARY KEY,
                mtime_secs INTEGER NOT NULL,
                size INTEGER NOT NULL,
                content_hash TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                note_id TEXT NOT NULL,
                heading TEXT NOT NULL,
                chunk_index INTEGER NOT NULL,
                content TEXT NOT NULL,
                embedding BLOB
            );
            CREATE INDEX IF NOT EXISTS idx_chunks_note_id ON chunks(note_id);
            CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
                note_id UNINDEXED,
                heading,
                content,
                tokenize = 'porter unicode61'
            );
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Incrementally reindex `notes_dir`, skipping unchanged files and removing deleted ones.
    pub fn reindex_notes(
        &self,
        notes_dir: &Path,
        embeddings: Option<&HashMap<(String, usize), Vec<f32>>>,
    ) -> Result<ReindexReport> {
        let disk_notes = notes::list_notes(notes_dir).map_err(|e| match e {
            NoteError::InvalidPath(msg)
            | NoteError::NotFound(msg)
            | NoteError::Conflict(msg)
            | NoteError::AlreadyExists(msg) => anyhow::anyhow!(msg),
            NoteError::Internal(err) => err,
        })?;

        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("index mutex poisoned"))?;

        let existing = load_existing_fingerprints(&conn)?;
        let disk_ids: HashSet<String> = disk_notes.iter().map(|n| n.id.clone()).collect();

        let tx = conn.transaction()?;
        let mut deleted = 0usize;
        for old_id in existing.keys() {
            if !disk_ids.contains(old_id) {
                delete_note_rows(&tx, old_id)?;
                deleted += 1;
            }
        }

        let mut indexed = 0usize;
        let mut skipped = 0usize;

        for meta in &disk_notes {
            let fp = FileFingerprint {
                mtime_secs: meta.mtime_secs,
                size: meta.size,
                content_hash: meta.content_hash.clone(),
            };
            let unchanged = existing.get(&meta.id) == Some(&fp);

            if unchanged {
                // If caller supplied embeddings for existing chunks, update blobs in place.
                if let Some(map) = embeddings {
                    update_note_embeddings(&tx, &meta.id, map)?;
                }
                skipped += 1;
                continue;
            }

            let doc = notes::read_note(notes_dir, &meta.id).map_err(|e| match e {
                NoteError::InvalidPath(msg)
                | NoteError::NotFound(msg)
                | NoteError::Conflict(msg)
                | NoteError::AlreadyExists(msg) => anyhow::anyhow!(msg),
                NoteError::Internal(err) => err,
            })?;
            let chunks = chunk_markdown(&doc.id, &doc.content);

            delete_note_rows(&tx, &doc.id)?;
            insert_note_chunks(&tx, &doc.id, &fp, &chunks, embeddings)?;
            indexed += 1;
        }

        let total_chunks: i64 =
            tx.query_row("SELECT COUNT(*) FROM chunks", [], |row| row.get(0))?;
        tx.commit()?;

        Ok(ReindexReport {
            indexed,
            skipped,
            deleted,
            total_chunks: total_chunks.max(0) as usize,
        })
    }

    /// Return `(note_id, chunk_index, heading, content)` for chunks lacking an embedding vector.
    pub fn chunks_missing_embeddings(&self) -> Result<Vec<Chunk>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("index mutex poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT note_id, heading, chunk_index, content FROM chunks WHERE embedding IS NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Chunk {
                note_id: row.get(0)?,
                heading: row.get(1)?,
                chunk_index: row.get::<_, i64>(2)? as usize,
                content: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Store computed embeddings onto existing chunks by `(note_id, chunk_index)`.
    pub fn store_embeddings(&self, embeddings: &HashMap<(String, usize), Vec<f32>>) -> Result<()> {
        if embeddings.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("index mutex poisoned"))?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE chunks SET embedding = ?1 WHERE note_id = ?2 AND chunk_index = ?3",
            )?;
            for ((note_id, idx), vec) in embeddings {
                let blob = encode_f32_vec(vec);
                stmt.execute(params![blob, note_id, *idx as i64])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Search chunks via FTS5 BM25, optionally fused with cosine similarity over stored embeddings.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        query_embedding: Option<&[f32]>,
    ) -> Result<Vec<SearchHit>> {
        let limit = limit.clamp(1, 50);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("index mutex poisoned"))?;

        let tokens = tokenize_fts_query(query);
        let mut fts_rows: Vec<(i64, SearchHit)> = Vec::new();

        if !tokens.is_empty() {
            let and_expr = tokens
                .iter()
                .map(|t| format!("\"{t}\""))
                .collect::<Vec<_>>()
                .join(" AND ");
            fts_rows = run_fts_query(&conn, &and_expr, limit * 3)?;

            if fts_rows.is_empty() && tokens.len() > 1 {
                let or_expr = tokens
                    .iter()
                    .map(|t| format!("\"{t}\""))
                    .collect::<Vec<_>>()
                    .join(" OR ");
                fts_rows = run_fts_query(&conn, &or_expr, limit * 3)?;
            }
        }

        let Some(q_vec) = query_embedding else {
            return Ok(fts_rows
                .into_iter()
                .take(limit)
                .map(|(_, hit)| hit)
                .collect());
        };

        // Load chunks that have stored embeddings and rank by cosine similarity.
        let mut emb_stmt = conn.prepare(
            "SELECT id, note_id, heading, content, embedding FROM chunks WHERE embedding IS NOT NULL",
        )?;
        let emb_rows = emb_stmt.query_map([], |row| {
            let id: i64 = row.get(0)?;
            let note_id: String = row.get(1)?;
            let heading: String = row.get(2)?;
            let content: String = row.get(3)?;
            let blob: Vec<u8> = row.get(4)?;
            Ok((id, note_id, heading, content, blob))
        })?;

        let mut vec_scored: Vec<(i64, SearchHit, f64)> = Vec::new();
        for row in emb_rows {
            let (id, note_id, heading, content, blob) = row?;
            if let Some(vec) = decode_f32_vec(&blob) {
                let sim = cosine_similarity(q_vec, &vec);
                if sim > 0.0 {
                    let snippet = truncate_snippet(&content, 200);
                    vec_scored.push((
                        id,
                        SearchHit {
                            note_id,
                            heading,
                            snippet,
                            content,
                            score: sim,
                        },
                        sim,
                    ));
                }
            }
        }
        vec_scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        vec_scored.truncate(limit * 3);

        if vec_scored.is_empty() {
            return Ok(fts_rows
                .into_iter()
                .take(limit)
                .map(|(_, hit)| hit)
                .collect());
        }

        // Reciprocal Rank Fusion (k = 60) across FTS5 and embedding rankings.
        const RRF_K: f64 = 60.0;
        let mut by_id: HashMap<i64, (SearchHit, f64)> = HashMap::new();

        for (rank, (id, hit)) in fts_rows.into_iter().enumerate() {
            let rrf = 1.0 / (RRF_K + (rank as f64) + 1.0);
            by_id.insert(id, (hit, rrf));
        }

        for (rank, (id, hit, _sim)) in vec_scored.into_iter().enumerate() {
            let rrf = 1.0 / (RRF_K + (rank as f64) + 1.0);
            by_id
                .entry(id)
                .and_modify(|(_, score)| *score += rrf)
                .or_insert((hit, rrf));
        }

        let mut merged: Vec<SearchHit> = by_id
            .into_values()
            .map(|(mut hit, score)| {
                hit.score = score;
                hit
            })
            .collect();
        merged.sort_by(|a, b| b.score.total_cmp(&a.score));
        merged.truncate(limit);
        Ok(merged)
    }

    /// Return up to `limit` indexed chunks in deterministic note order (for wildcard/overview queries).
    pub fn list_chunks(&self, limit: usize) -> Result<Vec<SearchHit>> {
        let limit = limit.clamp(1, 50);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("index mutex poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT note_id, heading, content FROM chunks ORDER BY note_id ASC, chunk_index ASC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let note_id: String = row.get(0)?;
            let heading: String = row.get(1)?;
            let content: String = row.get(2)?;
            let snippet = truncate_snippet(&content, 200);
            Ok(SearchHit {
                note_id,
                heading,
                snippet,
                content,
                score: 1.0,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn load_existing_fingerprints(conn: &Connection) -> Result<HashMap<String, FileFingerprint>> {
    let mut stmt =
        conn.prepare("SELECT note_id, mtime_secs, size, content_hash FROM files")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            FileFingerprint {
                mtime_secs: row.get(1)?,
                size: row.get::<_, i64>(2)? as u64,
                content_hash: row.get(3)?,
            },
        ))
    })?;
    let mut map = HashMap::new();
    for row in rows {
        let (id, fp) = row?;
        map.insert(id, fp);
    }
    Ok(map)
}

fn delete_note_rows(conn: &Connection, note_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE note_id = ?1)",
        params![note_id],
    )?;
    conn.execute("DELETE FROM chunks WHERE note_id = ?1", params![note_id])?;
    conn.execute("DELETE FROM files WHERE note_id = ?1", params![note_id])?;
    Ok(())
}

fn insert_note_chunks(
    conn: &Connection,
    note_id: &str,
    fp: &FileFingerprint,
    chunks: &[Chunk],
    embeddings: Option<&HashMap<(String, usize), Vec<f32>>>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO files (note_id, mtime_secs, size, content_hash) VALUES (?1, ?2, ?3, ?4)",
        params![note_id, fp.mtime_secs, fp.size as i64, fp.content_hash],
    )?;

    let mut insert_chunk = conn.prepare(
        "INSERT INTO chunks (note_id, heading, chunk_index, content, embedding) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut insert_fts = conn.prepare(
        "INSERT INTO chunks_fts (rowid, note_id, heading, content) VALUES (?1, ?2, ?3, ?4)",
    )?;

    for chunk in chunks {
        let emb_blob = embeddings
            .and_then(|map| map.get(&(chunk.note_id.clone(), chunk.chunk_index)))
            .map(|v| encode_f32_vec(v));
        insert_chunk.execute(params![
            chunk.note_id,
            chunk.heading,
            chunk.chunk_index as i64,
            chunk.content,
            emb_blob
        ])?;
        let rowid = conn.last_insert_rowid();
        insert_fts.execute(params![rowid, chunk.note_id, chunk.heading, chunk.content])?;
    }
    Ok(())
}

fn update_note_embeddings(
    conn: &Connection,
    note_id: &str,
    embeddings: &HashMap<(String, usize), Vec<f32>>,
) -> Result<()> {
    let mut stmt = conn.prepare(
        "SELECT chunk_index FROM chunks WHERE note_id = ?1",
    )?;
    let indices: Vec<usize> = stmt
        .query_map(params![note_id], |row| Ok(row.get::<_, i64>(0)? as usize))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut upd = conn.prepare(
        "UPDATE chunks SET embedding = ?1 WHERE note_id = ?2 AND chunk_index = ?3",
    )?;
    for idx in indices {
        if let Some(vec) = embeddings.get(&(note_id.to_string(), idx)) {
            upd.execute(params![encode_f32_vec(vec), note_id, idx as i64])?;
        }
    }
    Ok(())
}

fn run_fts_query(conn: &Connection, match_expr: &str, limit: usize) -> Result<Vec<(i64, SearchHit)>> {
    let mut stmt = conn.prepare(
        "
        SELECT
            c.id,
            c.note_id,
            c.heading,
            snippet(chunks_fts, 2, '«', '»', '…', 24) AS snip,
            c.content,
            -bm25(chunks_fts, 0.0, 2.0, 1.0) AS relevance
        FROM chunks_fts
        JOIN chunks c ON c.id = chunks_fts.rowid
        WHERE chunks_fts MATCH ?1
        ORDER BY bm25(chunks_fts, 0.0, 2.0, 1.0) ASC
        LIMIT ?2
        ",
    )?;
    let rows = stmt.query_map(params![match_expr, limit as i64], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            SearchHit {
                note_id: row.get(1)?,
                heading: row.get(2)?,
                snippet: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                content: row.get(4)?,
                score: row.get(5)?,
            },
        ))
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Extract safe alphanumeric/unicode tokens from user input so FTS5 MATCH never syntax-errors.
pub(crate) fn tokenize_fts_query(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in query.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn truncate_snippet(text: &str, max_chars: usize) -> String {
    let mut s: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        s.push('…');
    }
    s
}

fn encode_f32_vec(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}

fn decode_f32_vec(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
    )
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = f64::from(x);
        let yf = f64::from(y);
        dot += xf * yf;
        norm_a += xf * xf;
        norm_b += yf * yf;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

/// Helper to read stored `files` count (used in tests).
#[allow(dead_code)]
pub(crate) fn indexed_file_exists(conn: &Connection, note_id: &str) -> Result<bool> {
    let found: Option<String> = conn
        .query_row(
            "SELECT note_id FROM files WHERE note_id = ?1",
            params![note_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::UNIX_EPOCH;

    fn temp_vault(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "marginalia-index-{}-{}",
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
    fn incremental_reindex_and_fts5_search_work() {
        let vault = temp_vault("fts");
        std::fs::write(
            vault.join("rust.md"),
            "# Async Rust\n\n## Pinning\nPin keeps self-referential futures safe in memory.\n",
        )
        .unwrap();
        std::fs::write(
            vault.join("cooking.md"),
            "# Pasta\n\n## Sauce\nSimmer tomatoes and garlic slowly.\n",
        )
        .unwrap();

        let index = NoteIndex::open_in_memory().unwrap();
        let r1 = index.reindex_notes(&vault, None).unwrap();
        assert_eq!(r1.indexed, 2);
        assert_eq!(r1.skipped, 0);
        assert_eq!(r1.deleted, 0);
        assert_eq!(r1.total_chunks, 2);

        // Second run skips unchanged files.
        let r2 = index.reindex_notes(&vault, None).unwrap();
        assert_eq!(r2.indexed, 0);
        assert_eq!(r2.skipped, 2);
        assert_eq!(r2.deleted, 0);

        // Search matches heading & body.
        let hits = index.search("pinning futures", 5, None).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_id, "rust.md");
        assert_eq!(hits[0].heading, "Async Rust > Pinning");

        // Punctuation and FTS5 operators never crash.
        let weird = index.search("what? -not: * (garlic) \"or\"", 5, None).unwrap();
        assert_eq!(weird.len(), 1);
        assert_eq!(weird[0].note_id, "cooking.md");
        assert!(index.search("??? !!! ---", 5, None).unwrap().is_empty());

        // Edit one note & delete the other.
        std::fs::write(
            vault.join("rust.md"),
            "# Async Rust\n\n## Wakers\nWakers notify the executor when ready.\n",
        )
        .unwrap();
        std::fs::remove_file(vault.join("cooking.md")).unwrap();

        let r3 = index.reindex_notes(&vault, None).unwrap();
        assert_eq!(r3.indexed, 1);
        assert_eq!(r3.skipped, 0);
        assert_eq!(r3.deleted, 1);

        assert!(index.search("tomatoes", 5, None).unwrap().is_empty());
        let waker_hits = index.search("executor", 5, None).unwrap();
        assert_eq!(waker_hits.len(), 1);
        assert_eq!(waker_hits[0].heading, "Async Rust > Wakers");

        let _ = std::fs::remove_dir_all(&vault);
    }

    #[test]
    fn hybrid_search_fuses_cosine_similarity() {
        let vault = temp_vault("hybrid");
        std::fs::write(
            vault.join("a.md"),
            "# Alpha\n\n## Topic\nCompletely unrelated wording here.\n",
        )
        .unwrap();
        std::fs::write(
            vault.join("b.md"),
            "# Beta\n\n## Topic\nMentions database indexing.\n",
        )
        .unwrap();

        let index = NoteIndex::open_in_memory().unwrap();
        let mut embs = HashMap::new();
        embs.insert(("a.md".to_string(), 0usize), vec![1.0, 0.0]);
        embs.insert(("b.md".to_string(), 0usize), vec![0.0, 1.0]);

        index.reindex_notes(&vault, Some(&embs)).unwrap();

        // Even with a query whose keywords don't match a.md, embedding similarity finds a.md.
        let hits = index
            .search("database", 5, Some(&[0.99, 0.01]))
            .unwrap();
        assert_eq!(hits.len(), 2);
        let ids: Vec<&str> = hits.iter().map(|h| h.note_id.as_str()).collect();
        assert!(ids.contains(&"a.md"));
        assert!(ids.contains(&"b.md"));

        let _ = std::fs::remove_dir_all(&vault);
    }
}
