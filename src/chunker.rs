use crate::notes::parse_atx_heading;

const MAX_CHUNK_CHARS: usize = 1500;

/// A heading-scoped chunk of a markdown note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub note_id: String,
    pub heading: String,
    pub chunk_index: usize,
    pub content: String,
}

/// Split markdown into heading-scoped chunks with breadcrumb paths, ignoring headings inside fenced code.
pub fn chunk_markdown(note_id: &str, markdown: &str) -> Vec<Chunk> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut current_heading = "Overview".to_string();
    let mut buf = String::new();
    let mut fence_char: Option<char> = None;

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if let Some(ch) = fence_char {
            if trimmed.starts_with(&ch.to_string().repeat(3)) {
                fence_char = None;
            }
            push_line(&mut buf, line);
            continue;
        }
        if trimmed.starts_with("```") {
            fence_char = Some('`');
            push_line(&mut buf, line);
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence_char = Some('~');
            push_line(&mut buf, line);
            continue;
        }

        if let Some((level, title)) = parse_atx_heading(trimmed) {
            let trimmed_buf = buf.trim().to_string();
            if !trimmed_buf.is_empty() {
                sections.push((current_heading.clone(), trimmed_buf));
            }
            buf.clear();

            while stack.last().is_some_and(|(lvl, _)| *lvl >= level) {
                stack.pop();
            }
            stack.push((level, title.to_string()));
            current_heading = stack
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" > ");
        } else {
            push_line(&mut buf, line);
        }
    }

    let trimmed_buf = buf.trim().to_string();
    if !trimmed_buf.is_empty() {
        sections.push((current_heading, trimmed_buf));
    }

    let mut chunks = Vec::new();
    let mut chunk_index = 0usize;
    for (heading, body) in sections {
        for piece in split_section(&body, MAX_CHUNK_CHARS) {
            if piece.trim().is_empty() {
                continue;
            }
            chunks.push(Chunk {
                note_id: note_id.to_string(),
                heading: heading.clone(),
                chunk_index,
                content: piece,
            });
            chunk_index += 1;
        }
    }
    chunks
}

fn push_line(buf: &mut String, line: &str) {
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(line);
}

/// Split an oversized section along paragraph (`\n\n`) then line boundaries.
fn split_section(body: &str, max_chars: usize) -> Vec<String> {
    if body.chars().count() <= max_chars {
        return vec![body.to_string()];
    }

    let mut out = Vec::new();
    let mut cur = String::new();

    for para in body.split("\n\n") {
        let para_trimmed = para.trim();
        if para_trimmed.is_empty() {
            continue;
        }
        let sep_len = if cur.is_empty() { 0 } else { 2 };
        if cur.chars().count() + sep_len + para_trimmed.chars().count() <= max_chars {
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(para_trimmed);
            continue;
        }

        if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }

        if para_trimmed.chars().count() <= max_chars {
            cur.push_str(para_trimmed);
        } else {
            split_by_lines(para_trimmed, max_chars, &mut out, &mut cur);
        }
    }

    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

fn split_by_lines(text: &str, max_chars: usize, out: &mut Vec<String>, cur: &mut String) {
    for line in text.lines() {
        let sep_len = if cur.is_empty() { 0 } else { 1 };
        if cur.chars().count() + sep_len + line.chars().count() <= max_chars {
            push_line(cur, line);
            continue;
        }
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
        if line.chars().count() <= max_chars {
            cur.push_str(line);
        } else {
            // Hard-split a single overly long line by char count.
            let mut piece = String::new();
            for ch in line.chars() {
                if piece.chars().count() >= max_chars {
                    out.push(std::mem::take(&mut piece));
                }
                piece.push(ch);
            }
            if !piece.is_empty() {
                cur.push_str(&piece);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_headings_breadcrumbs_and_ignores_fenced_hashes() {
        let md = "\
Intro line before any heading.

# Setup
Install rustup.

```bash
# Not a heading inside bash block
cargo check
```

## Database
SQLite FTS5 goes here.

# Usage
Run the binary.
";
        let chunks = chunk_markdown("guide.md", md);
        assert_eq!(chunks.len(), 4);
        assert_eq!(chunks[0].heading, "Overview");
        assert!(chunks[0].content.contains("Intro line"));

        assert_eq!(chunks[1].heading, "Setup");
        assert!(chunks[1].content.contains("# Not a heading"));

        assert_eq!(chunks[2].heading, "Setup > Database");
        assert_eq!(chunks[2].content, "SQLite FTS5 goes here.");

        assert_eq!(chunks[3].heading, "Usage");
        assert_eq!(chunks[3].chunk_index, 3);
    }

    #[test]
    fn splits_oversized_section_preserving_heading() {
        let para = "word ".repeat(180); // ~900 chars
        let md = format!("# Long\n\n{para}\n\n{para}\n\n{para}\n");
        let chunks = chunk_markdown("long.md", &md);
        assert!(chunks.len() >= 2);
        assert!(chunks.iter().all(|c| c.heading == "Long"));
        assert!(chunks.iter().all(|c| c.content.chars().count() <= MAX_CHUNK_CHARS));
        assert_eq!(chunks[0].chunk_index, 0);
        assert_eq!(chunks[1].chunk_index, 1);
    }
}
