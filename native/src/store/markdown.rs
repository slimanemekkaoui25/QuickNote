//! A course put in order before it is kept: its tables whole, its titles apart, nothing around it.

use super::loose::{cut, space, trim};
use super::shape::{LONGEST, lines_at_most, unpadded};

const FENCE: &str = "```";
const GAP: &str = " — ";

pub fn tidied(text: &str) -> String {
    let text = unwrapped(&text.replace("\r\n", "\n").replace('\r', "\n"));
    let rows: Vec<String> = text
        .split('\n')
        .flat_map(|line| rows(line).split('\n').map(String::from).collect::<Vec<_>>())
        .collect();
    let text = titles_apart(&tables(&rows).join("\n"));
    let text = lines_at_most(&unpadded(&text), 2);
    cut(trim(&text), LONGEST).into()
}

/// Without the fences an AI puts around a whole text in Markdown.
fn unwrapped(text: &str) -> String {
    let whole = trim(text);
    let all = opened(whole, true, |rest| rest.strip_suffix("\n```").map(|inside| (inside, "")));
    let mut rest = all.map_or(text, |(inside, _)| inside);
    let mut out = String::new();
    while let Some(at) = rest.find(FENCE) {
        let found = opened(&rest[at..], false, |rest| {
            let end = rest.find("\n```")?;
            Some((&rest[..end], &rest[end + 1 + FENCE.len()..]))
        });
        match found {
            Some((inside, after)) => {
                out.push_str(&rest[..at]);
                out.push_str(trim(inside));
                rest = after;
            }
            // Perhaps the next of these marks begins one.
            None => {
                out.push_str(&rest[..at + 1]);
                rest = &rest[at + 1..];
            }
        }
    }
    out + rest
}

/// What is inside a fence of Markdown that begins here, and what comes after, as `close` finds them.
fn opened<'a>(
    text: &'a str,
    bare: bool,
    close: impl Fn(&'a str) -> Option<(&'a str, &'a str)>,
) -> Option<(&'a str, &'a str)> {
    let rest = text.strip_prefix(FENCE)?;
    let named = |name: &str| rest.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name));
    let rest = match ["markdown", "md"].into_iter().find(|name| named(name)) {
        Some(name) => &rest[name.len()..],
        None if bare => rest,
        None => return None,
    };
    let blank = &rest[..rest.len() - rest.trim_start_matches(space).len()];
    blank.rmatch_indices('\n').find_map(|(at, _)| close(&rest[at + 1..]))
}

/// The rows of a table that was written on one line, each on its own.
fn rows(line: &str) -> String {
    let parts: Vec<&str> = line.split('|').collect();
    let blank = |part: &str| part.chars().all(|c| c == ' ' || c == '\t');
    let inner = |at: usize| at > 0 && at + 1 < parts.len();
    if !(0..parts.len()).any(|at| inner(at) && ruled(parts[at].trim_matches([' ', '\t']))) {
        return line.into();
    }
    let part =
        |(at, part): (usize, &&str)| if inner(at) && blank(part) { "\n".into() } else { part.to_string() };
    parts.iter().enumerate().map(part).collect::<Vec<_>>().join("|")
}

/// Whether it is what is written under the head of a column: `---`, `:---:`…
fn ruled(cell: &str) -> bool {
    let cell = cell.strip_prefix(':').unwrap_or(cell);
    let cell = cell.strip_suffix(':').unwrap_or(cell);
    cell.len() >= 3 && cell.bytes().all(|c| c == b'-')
}

fn cells(line: &str) -> Vec<String> {
    let line = trim(line);
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = if line.ends_with("\\|") { line } else { line.strip_suffix('|').unwrap_or(line) };
    let mut cells = vec![String::new()];
    let mut letters = line.chars().peekable();
    while let Some(c) = letters.next() {
        match (c, cells.last_mut()) {
            ('|', _) => cells.push(String::new()),
            ('\\', Some(cell)) if letters.peek() == Some(&'|') => {
                letters.next();
                cell.push('|');
            }
            (_, cell) => cell.into_iter().for_each(|cell| cell.push(c)),
        }
    }
    cells.iter().map(|cell| trim(cell).to_string()).collect()
}

fn row(line: &str) -> bool {
    trim(line).starts_with('|') && cells(line).len() >= 2
}

/// The head of the table that begins at this line, and how each column is aligned.
fn head(lines: &[String], at: usize) -> Option<(Vec<String>, Vec<&'static str>)> {
    let under = lines.get(at + 1)?;
    if !lines[at].contains('|') {
        return None;
    }
    let (head, rules) = (cells(&lines[at]), cells(under));
    if head.len() < 2 || head.len() != rules.len() || !rules.iter().all(|rule| ruled(rule)) {
        return None;
    }
    let rule = |rule: &String| match (rule.starts_with(':'), rule.ends_with(':')) {
        (true, true) => ":---:",
        (false, true) => "---:",
        _ => "---",
    };
    let rules = rules.iter().map(rule).collect();
    Some((head, rules))
}

fn tables(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let (mut at, mut code) = (0, false);
    while let Some(line) = lines.get(at) {
        let bare = trim(line);
        if bare.starts_with(FENCE) {
            code = !code;
        } else if !code {
            if let Some((head, rules)) = head(lines, at) {
                let body: Vec<&String> = lines[at + 2..].iter().take_while(|line| row(line)).collect();
                at += 2 + body.len();
                let rows: Vec<Vec<String>> = body.iter().map(|line| cells(line)).collect();
                let full =
                    |row: &Vec<String>| row.len() == head.len() && row.iter().any(|cell| !cell.is_empty());
                if !rows.is_empty() && head.iter().all(|cell| !cell.is_empty()) && rows.iter().all(full) {
                    out.push(format!("| {} |", head.join(" | ")));
                    out.push(format!("| {} |", rules.join(" | ")));
                    out.extend(rows.iter().map(|row| format!("| {} |", row.join(" | "))));
                } else {
                    out.extend(listed(&head, &rows));
                }
                continue;
            }
            if row(line) {
                let body: Vec<&String> = lines[at..].iter().take_while(|line| row(line)).collect();
                at += body.len();
                let rows: Vec<Vec<String>> = body.iter().map(|line| cells(line)).collect();
                out.extend(listed(&rows[0], &rows[1..]));
                continue;
            }
            let items: Vec<String> = match bare.contains("://") {
                true => Vec::new(),
                false => slashed(bare).into_iter().map(plain).filter(|item| !item.is_empty()).collect(),
            };
            if items.len() >= 3 {
                out.extend(items.iter().map(|item| format!("- {item}")));
                at += 1;
                continue;
            }
        }
        out.push(line.clone());
        at += 1;
    }
    out
}

/// A table that does not hold together, as a list.
fn listed(head: &[String], rows: &[Vec<String>]) -> Vec<String> {
    let head: Vec<String> = head.iter().map(|cell| plain(cell)).filter(|cell| !cell.is_empty()).collect();
    let mut out: Vec<String> = Vec::new();
    for row in rows {
        let cells: Vec<String> = row.iter().map(|cell| plain(cell)).collect();
        let said: Vec<&str> = cells.iter().map(String::as_str).filter(|cell| !cell.is_empty()).collect();
        if said.is_empty() {
            continue;
        }
        if cells.len() != head.len() || head.len() < 2 {
            out.push(format!("- {}", said.join(GAP)));
            continue;
        }
        let title =
            if cells[0].is_empty() { format!("Élément {}", out.len() + 1) } else { cells[0].clone() };
        out.push(format!("- **{}** : {title}", head[0]));
        let others = head.iter().zip(&cells).skip(1).filter(|(_, cell)| !cell.is_empty());
        out.extend(others.map(|(name, cell)| format!("  - **{name}** : {cell}")));
    }
    if out.is_empty() { head.iter().map(|name| format!("- {name}")).collect() } else { out }
}

/// A cell outside of its table.
fn plain(cell: &str) -> String {
    let mut out = String::new();
    for (at, part) in cell.split('|').enumerate() {
        if at > 0 && (!part.is_empty() || !out.ends_with(GAP)) {
            out.push_str(GAP);
        }
        out.push_str(part);
    }
    let out = slashed(&out).join(GAP);
    out.split(space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What is between the slashes that have a space on each side.
fn slashed(text: &str) -> Vec<&str> {
    let (mut parts, mut from) = (Vec::new(), 0);
    for (at, _) in text.match_indices('/') {
        if at < from {
            continue;
        }
        let before = text[from..at].trim_end_matches(space);
        let after = text[at + 1..].trim_start_matches(space);
        if before.len() < at - from && after.len() < text.len() - at - 1 {
            parts.push(before);
            from = text.len() - after.len();
        }
    }
    parts.push(&text[from..]);
    parts
}

/// Puts an empty line before each title, even one that was in the middle of a line.
fn titles_apart(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let mut marked = false;
    while let Some(at) = rest.find('#') {
        let (before, title) = rest.split_at(at);
        let marks = title.len() - title.trim_start_matches('#').len();
        let after = &title[marks..];
        let blank = after.len() - after.trim_start_matches(space).len();
        let said = before.trim_end_matches(space);
        // What is right after another title belongs to it, unless that one was only marks.
        let after_words = !said.is_empty() || marked;
        let apart = marks <= 6 && blank > 0 && after_words && said.len() < before.len();
        out.push_str(if apart { said } else { before });
        if apart {
            out.push_str("\n\n");
        }
        let end = marks + if apart { blank } else { 0 };
        out.push_str(&title[..end]);
        rest = &title[end..];
        marked = !apart;
    }
    out + rest
}
