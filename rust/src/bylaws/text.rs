//! Turns bylaws Markdown and change notes into plain blocks, comparisons and safe HTML.

use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use regex::Regex;
use serde::Serialize;
use similar::{Algorithm, ChangeTag, DiffTag};

/// One paragraph, heading, list item or table row of a bylaws version, as plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Block {
    pub heading: bool,
    pub text: String,
}

/// Splits a Markdown document into `(title, body)`, removing YAML front matter.
pub(super) fn front_matter(markdown: &str) -> (Option<&str>, &str) {
    let Some(rest) = markdown.strip_prefix("---\n") else {
        return (None, markdown);
    };
    let Some(end) = rest.find("\n---\n") else {
        return (None, markdown);
    };
    let title = rest[..end].lines().find_map(|line| {
        line.strip_prefix("title:")
            .map(|value| value.trim().trim_matches(['"', '\'']))
    });
    (title.filter(|title| !title.is_empty()), &rest[end + 5..])
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH
}

pub(super) fn blocks(markdown: &str) -> Vec<Block> {
    let (_, body) = front_matter(markdown);
    let mut blocks = Vec::new();
    let mut buffer = String::new();
    let mut heading = false;
    let mut prefix: Option<String> = None;
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut flush = |buffer: &mut String, heading: bool, prefix: &mut Option<String>| {
        let text = buffer.split_whitespace().collect::<Vec<_>>().join(" ");
        buffer.clear();
        if text.is_empty() {
            return;
        }
        let text = match prefix.take() {
            Some(prefix) => format!("{prefix}{text}"),
            None => text,
        };
        blocks.push(Block { heading, text });
    };
    for event in Parser::new_ext(body, options()) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                flush(&mut buffer, false, &mut prefix);
                heading = true;
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut buffer, true, &mut prefix);
                heading = false;
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut buffer, heading, &mut prefix);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut buffer, heading, &mut prefix);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut buffer, heading, &mut prefix);
                if let Some(Some(number)) = lists.last_mut() {
                    prefix = Some(format!("{number}. "));
                    *number += 1;
                }
            }
            Event::Start(
                Tag::Paragraph
                | Tag::TableRow
                | Tag::TableHead
                | Tag::BlockQuote(_)
                | Tag::CodeBlock(_),
            )
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::TableRow
                | TagEnd::TableHead
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock,
            ) => flush(&mut buffer, heading, &mut prefix),
            Event::End(TagEnd::TableCell) => buffer.push_str(" | "),
            Event::Text(text) | Event::Code(text) => buffer.push_str(&text),
            Event::Html(html) | Event::InlineHtml(html) => buffer.push_str(&strip_tags(&html)),
            Event::SoftBreak | Event::HardBreak => buffer.push(' '),
            _ => {}
        }
    }
    flush(&mut buffer, heading, &mut prefix);
    for block in &mut blocks {
        if let Some(text) = block.text.strip_suffix(" |") {
            block.text = text.to_owned();
        }
    }
    blocks
}

fn strip_tags(html: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("tag pattern"));
    TAG.replace_all(html, " ").into_owned()
}

/// Renders Markdown with any embedded HTML shown as text rather than markup.
pub(super) fn render_markdown(markdown: &str) -> String {
    let events = Parser::new_ext(markdown, options()).map(|event| match event {
        Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) if !safe_url(&dest_url) => Event::Start(Tag::Link {
            link_type,
            dest_url: "#".into(),
            title,
            id,
        }),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => Event::Text("".into()),
        Event::Start(Tag::Heading {
            level,
            id,
            classes,
            attrs,
        }) => Event::Start(Tag::Heading {
            level: demote(level),
            id,
            classes,
            attrs,
        }),
        Event::End(TagEnd::Heading(level)) => Event::End(TagEnd::Heading(demote(level))),
        other => other,
    });
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events);
    html
}

/// Keeps a single page-level heading: document headings start at `h2`.
fn demote(level: HeadingLevel) -> HeadingLevel {
    match level {
        HeadingLevel::H1 => HeadingLevel::H2,
        HeadingLevel::H2 => HeadingLevel::H3,
        HeadingLevel::H3 => HeadingLevel::H4,
        HeadingLevel::H4 => HeadingLevel::H5,
        _ => HeadingLevel::H6,
    }
}

fn safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with('#')
        || lower.starts_with("mailto:")
}

/// The title line of a change note, split into what changed and who proposed it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Title {
    pub title: String,
    pub proposer: Option<String>,
    pub editorial: bool,
}

pub(super) fn title(subject: &str) -> Title {
    let subject = subject.trim();
    if let Some(rest) = subject.strip_prefix("Editorial:") {
        return Title {
            title: rest.trim().to_owned(),
            proposer: None,
            editorial: true,
        };
    }
    if let Some(rest) = subject.strip_prefix("Proposal:") {
        let rest = rest.trim();
        if let Some((name, proposer)) = rest.rsplit_once(" - ")
            && !proposer.trim().is_empty()
        {
            return Title {
                title: name.trim().to_owned(),
                proposer: Some(proposer.trim().to_owned()),
                editorial: false,
            };
        }
        return Title {
            title: rest.to_owned(),
            proposer: None,
            editorial: false,
        };
    }
    Title {
        title: subject.to_owned(),
        proposer: None,
        editorial: false,
    }
}

/// Renders the explanation under a change's title. Bare links become short labelled links.
pub(super) fn render_note(body: &str) -> String {
    static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^(Source(?:s)?:\s*)(.+?):\s*(https?://\S+)\s*$").expect("source pattern")
    });
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(^|[\s(])(https?://[^\s)<>]+[^\s)<>.,;:])").expect("url pattern")
    });
    let kept: Vec<&str> = body
        .lines()
        .filter(|line| {
            let lower = line.trim_start().to_ascii_lowercase();
            !(lower.starts_with("co-authored-by:") || lower.starts_with("signed-off-by:"))
        })
        .collect();
    let body = kept.join("\n");
    let body = SOURCE.replace_all(&body, |captures: &regex::Captures<'_>| {
        format!(
            "{}[{}]({})",
            &captures[1],
            escape_link_text(&captures[2]),
            &captures[3]
        )
    });
    let mut out = String::new();
    for line in body.lines() {
        if line.contains("](http") {
            out.push_str(line);
        } else {
            out.push_str(&URL.replace_all(line, |captures: &regex::Captures<'_>| {
                let url = &captures[2];
                format!("{}[{}]({url})", &captures[1], link_label(url))
            }));
        }
        out.push('\n');
    }
    render_markdown(&out)
}

fn escape_link_text(text: &str) -> String {
    text.replace('[', "\\[").replace(']', "\\]")
}

fn link_label(url: &str) -> String {
    if url.contains("web.archive.org/") {
        return "archived copy".to_owned();
    }
    if url.contains("docs.google.com/") {
        return "proposal document".to_owned();
    }
    url::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_else(|| "link".to_owned())
}

/// Plain-text first paragraph of a change note, for page descriptions.
pub(super) fn summary(body: &str) -> String {
    let paragraph = body
        .split("\n\n")
        .map(str::trim)
        .find(|paragraph| !paragraph.is_empty())
        .unwrap_or_default();
    let text = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= 200 {
        return text;
    }
    let cut: String = text.chars().take(200).collect();
    match cut.rfind(' ') {
        Some(space) => format!("{}…", &cut[..space]),
        None => format!("{cut}…"),
    }
}

/// Removes a proposer's name (and an affiliation in parentheses) left at the end of a title.
pub(super) fn without_proposer(title: &str, proposer: &str) -> String {
    let Some(at) = title.rfind(proposer) else {
        return title.to_owned();
    };
    let (before, after) = (title[..at].trim_end(), title[at + proposer.len()..].trim());
    let affiliation = after.is_empty() || (after.starts_with('(') && after.ends_with(')'));
    if affiliation && !before.is_empty() {
        before.trim_end_matches([' ', '-', '–', ',']).to_owned()
    } else {
        title.to_owned()
    }
}

/// The recorded outcome of the vote on a change, such as "Passed 21–6", when the notes state one
/// for this change. Hedged or second-hand mentions ("likely", "may relate") are ignored.
pub(super) fn vote(body: &str) -> Option<String> {
    static TALLY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bpassed\b[^.]*?\b(\d{1,3})-(\d{1,3})(?:-(\d{1,3}))?\b")
            .expect("tally pattern")
    });
    static UNANIMOUS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bpassed (?:this )?unanimously\b").expect("unanimous pattern")
    });
    static TWO_THIRDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bpassed by a two-thirds vote\b").expect("two-thirds pattern")
    });
    static PASSED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)^passed\b|\bpassed (?:this|it|there|the ")|\bapproved this amendment\b|\badopted at\b"#)
            .expect("passed pattern")
    });
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""[^"]*""#).expect("quote pattern"));
    static HEDGED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:likely|may|maybe|probably|earlier|failed|missing|not|still)\b")
            .expect("hedge pattern")
    });
    let text = body
        .lines()
        .take_while(|line| !line.starts_with("Source") && !line.starts_with("Documentation"))
        .collect::<Vec<_>>()
        .join(" ");
    let sentences: Vec<&str> = text
        .split(". ")
        .map(str::trim)
        .filter(|sentence| !HEDGED.is_match(&QUOTED.replace_all(sentence, "")))
        .collect();
    if let Some(tally) = sentences
        .iter()
        .find_map(|sentence| TALLY.captures(sentence))
    {
        let abstaining = tally
            .get(3)
            .map(|count| count.as_str())
            .filter(|count| *count != "0");
        return Some(match abstaining {
            Some(count) => format!("Passed {}–{}, {count} abstaining", &tally[1], &tally[2]),
            None => format!("Passed {}–{}", &tally[1], &tally[2]),
        });
    }
    if sentences
        .iter()
        .any(|sentence| UNANIMOUS.is_match(sentence))
    {
        return Some("Passed unanimously".to_owned());
    }
    if sentences
        .iter()
        .any(|sentence| TWO_THIRDS.is_match(sentence))
    {
        return Some("Passed by a two-thirds vote".to_owned());
    }
    sentences
        .iter()
        .any(|sentence| PASSED.is_match(sentence))
        .then(|| "Passed".to_owned())
}

pub(super) fn slug(date: &str, title: &str) -> String {
    let words: Vec<String> = deunicode::deunicode(title)
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(6)
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        date.to_owned()
    } else {
        format!("{date}-{}", words.join("-"))
    }
}

/// A run of changed text under one heading.
#[derive(Debug, Serialize)]
pub(crate) struct Section {
    pub heading: String,
    pub blocks: Vec<Changed>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Changed {
    /// `added`, `removed` or `edited`.
    pub kind: &'static str,
    pub heading: bool,
    pub html: String,
}

#[derive(Debug, Default)]
pub(super) struct Comparison {
    pub sections: Vec<Section>,
    pub words_added: usize,
    pub words_removed: usize,
    /// True when so little text carried over that a comparison would not help.
    pub rewritten: bool,
}

/// Compares two versions word by word across the whole document, so changes in
/// paragraph breaks or heading layout do not hide which words actually changed.
/// Each changed paragraph of the newer version is shown with its edits inline.
pub(super) fn compare(old: &[Block], new: &[Block]) -> Comparison {
    let old_tokens = tokens(old);
    let new_tokens = tokens(new);
    let old_keys: Vec<String> = old_tokens.iter().map(|token| key(token.word)).collect();
    let new_keys: Vec<String> = new_tokens.iter().map(|token| key(token.word)).collect();
    let deadline = Instant::now() + Duration::from_secs(5);
    let ops = similar::capture_diff_deadline(
        Algorithm::Patience,
        &old_keys,
        0..old_keys.len(),
        &new_keys,
        0..new_keys.len(),
        Some(deadline),
    );
    let mut comparison = Comparison::default();
    let mut unchanged = 0;
    for op in &ops {
        let (tag, old_range, new_range) = op.as_tag_tuple();
        match tag {
            DiffTag::Equal => unchanged += old_range.len(),
            _ => {
                comparison.words_removed += old_range.len();
                comparison.words_added += new_range.len();
            }
        }
    }
    if !old.is_empty() && unchanged * 5 < old_tokens.len().max(new_tokens.len()) {
        comparison.rewritten = true;
        return comparison;
    }

    // Spread every word, kept, added or removed, over the newer version's paragraphs.
    // Removed words go with the paragraph they sat next to.
    let mut pieces: Vec<Vec<Piece>> = (0..=new.len()).map(|_| Vec::new()).collect();
    let mut changed = vec![false; new.len() + 1];
    for op in &ops {
        let (tag, old_range, new_range) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            for index in new_range {
                pieces[new_tokens[index].block].push(Piece::Same(index));
            }
            continue;
        }
        for index in old_range.clone() {
            let previous_new = new_range.start.checked_sub(1).map(|i| new_tokens[i].block);
            let previous_old = old_range.start.checked_sub(1).map(|i| old_tokens[i].block);
            let block = match (previous_new, previous_old) {
                (Some(block), Some(old_block)) if old_block == old_tokens[index].block => block,
                _ => new_tokens
                    .get(new_range.start)
                    .map_or(new.len(), |token| token.block),
            };
            pieces[block].push(Piece::Removed(index));
            changed[block] = true;
        }
        for index in new_range {
            let block = new_tokens[index].block;
            pieces[block].push(Piece::Added(index));
            changed[block] = true;
        }
    }

    let old_sizes = block_sizes(&old_tokens, old.len());
    let new_labels = labels(new);
    let old_labels = labels(old);
    for (block, pieces) in pieces.iter().enumerate() {
        if !changed[block] {
            continue;
        }
        let heading = new_labels
            .get(block)
            .or(new_labels.last())
            .cloned()
            .unwrap_or_default();
        let (before, inline, after) = split_whole_removals(pieces, &old_tokens, &old_sizes);
        for old_block in before {
            comparison.push_removed(&old_labels[old_block], &old[old_block]);
        }
        if inline.iter().any(|piece| !matches!(piece, Piece::Same(_))) {
            let added = inline.iter().all(|piece| matches!(piece, Piece::Added(_)));
            let runs = runs(inline, &old_tokens, &new_tokens);
            comparison.push(
                &heading,
                Changed {
                    kind: if added { "added" } else { "edited" },
                    heading: new.get(block).is_some_and(|block| block.heading),
                    html: render_runs(&runs),
                },
            );
        }
        for old_block in after {
            comparison.push_removed(&old_labels[old_block], &old[old_block]);
        }
    }
    comparison
}

struct Token<'a> {
    word: &'a str,
    block: usize,
}

#[derive(Clone, Copy)]
enum Piece {
    Same(usize),
    Added(usize),
    Removed(usize),
}

fn tokens(blocks: &[Block]) -> Vec<Token<'_>> {
    blocks
        .iter()
        .enumerate()
        .flat_map(|(block, item)| {
            item.text
                .split_whitespace()
                .map(move |word| Token { word, block })
        })
        .collect()
}

/// Treats curly and straight quotes as the same word.
fn key(word: &str) -> String {
    word.replace(['\u{201c}', '\u{201d}'], "\"")
        .replace(['\u{2018}', '\u{2019}'], "'")
}

fn block_sizes(tokens: &[Token<'_>], count: usize) -> Vec<usize> {
    let mut sizes = vec![0; count];
    for token in tokens {
        sizes[token.block] += 1;
    }
    sizes
}

/// The heading or numbered section each paragraph falls under.
fn labels(blocks: &[Block]) -> Vec<String> {
    let mut current = String::new();
    blocks
        .iter()
        .map(|block| {
            if let Some(label) = label(block) {
                current = label;
            }
            current.clone()
        })
        .collect()
}

/// Pulls whole removed paragraphs at the start or end of a paragraph's pieces out
/// so they read as their own removed paragraphs rather than inline strikethrough.
fn split_whole_removals<'p>(
    pieces: &'p [Piece],
    old_tokens: &[Token<'_>],
    old_sizes: &[usize],
) -> (Vec<usize>, &'p [Piece], Vec<usize>) {
    let whole = |run: &[Piece]| -> Vec<(usize, usize)> {
        // (old block, number of pieces) for each complete old paragraph in `run`.
        let mut groups: Vec<(usize, usize)> = Vec::new();
        for piece in run {
            let Piece::Removed(index) = piece else { break };
            let block = old_tokens[*index].block;
            match groups.last_mut() {
                Some((last, count)) if *last == block => *count += 1,
                _ => groups.push((block, 1)),
            }
        }
        groups
            .into_iter()
            .take_while(|&(block, count)| count == old_sizes[block])
            .collect()
    };
    let leading = whole(pieces);
    let start: usize = leading.iter().map(|&(_, count)| count).sum();
    let rest = &pieces[start..];
    let reversed: Vec<Piece> = rest.iter().rev().copied().collect();
    let mut trailing = whole(&reversed);
    let end = rest.len() - trailing.iter().map(|&(_, count)| count).sum::<usize>();
    trailing.reverse();
    (
        leading.into_iter().map(|(block, _)| block).collect(),
        &rest[..end],
        trailing.into_iter().map(|(block, _)| block).collect(),
    )
}

fn runs(pieces: &[Piece], old: &[Token<'_>], new: &[Token<'_>]) -> Vec<(ChangeTag, String)> {
    let mut runs: Vec<(ChangeTag, String)> = Vec::new();
    for piece in pieces {
        let (tag, word) = match *piece {
            Piece::Same(index) => (ChangeTag::Equal, new[index].word),
            Piece::Added(index) => (ChangeTag::Insert, new[index].word),
            Piece::Removed(index) => (ChangeTag::Delete, old[index].word),
        };
        match runs.last_mut() {
            Some((last, text)) if *last == tag => {
                text.push(' ');
                text.push_str(word);
            }
            _ => {
                if let Some((_, text)) = runs.last_mut() {
                    text.push(' ');
                }
                runs.push((tag, word.to_owned()));
            }
        }
    }
    runs
}

impl Comparison {
    fn push(&mut self, heading: &str, changed: Changed) {
        let heading = if heading.is_empty() {
            "Opening text"
        } else {
            heading
        };
        match self.sections.last_mut() {
            Some(section) if section.heading == heading => section.blocks.push(changed),
            _ => self.sections.push(Section {
                heading: heading.to_owned(),
                blocks: vec![changed],
            }),
        }
    }

    fn push_removed(&mut self, heading: &str, block: &Block) {
        self.push(
            heading,
            Changed {
                kind: "removed",
                heading: block.heading,
                html: format!("<del>{}</del>", escape(&block.text)),
            },
        );
    }
}

/// A heading, or a paragraph that opens with an article or section number.
fn label(block: &Block) -> Option<String> {
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^((?i:article|section|best practice)\s+[0-9IVXLC]+(?:\.[0-9]+)*[A-Za-z]?)(?:[.:]?\s+([^.:]{1,60})[.:])?",
        )
        .expect("label pattern")
    });
    if block.heading {
        return Some(block.text.clone());
    }
    let captures = NUMBERED.captures(&block.text)?;
    let number = captures[1].to_owned();
    Some(match captures.get(2) {
        Some(name) if name.as_str().split_whitespace().count() <= 8 => {
            format!("{number} {}", name.as_str().trim())
        }
        _ => number,
    })
}

/// Renders kept, removed and added runs as HTML. Tiny unchanged words between
/// edits fold into the edit, so a rewritten phrase reads as one replacement.
fn render_runs(runs: &[(ChangeTag, String)]) -> String {
    let mut html = String::new();
    let (mut deleted, mut inserted) = (String::new(), String::new());
    let emit = |html: &mut String, deleted: &mut String, inserted: &mut String| {
        if !deleted.is_empty() {
            push_marked(html, "del", deleted);
            if !inserted.is_empty() && !html.ends_with(' ') {
                html.push(' ');
            }
            deleted.clear();
        }
        if !inserted.is_empty() {
            push_marked(html, "ins", inserted);
            inserted.clear();
        }
    };
    for (index, (tag, text)) in runs.iter().enumerate() {
        match tag {
            ChangeTag::Delete => deleted.push_str(text),
            ChangeTag::Insert => inserted.push_str(text),
            ChangeTag::Equal => {
                let between = index > 0
                    && index + 1 < runs.len()
                    && text.trim().chars().count() <= 3
                    && (!deleted.is_empty() || !inserted.is_empty());
                if between {
                    deleted.push_str(text);
                    inserted.push_str(text);
                } else {
                    emit(&mut html, &mut deleted, &mut inserted);
                    html.push_str(&escape(text));
                }
            }
        }
    }
    emit(&mut html, &mut deleted, &mut inserted);
    html
}

/// Wraps text in a change tag, leaving surrounding spaces outside the mark.
fn push_marked(html: &mut String, tag: &str, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        html.push_str(&escape(text));
        return;
    }
    let start = text.len() - text.trim_start().len();
    let end = text.trim_end().len();
    html.push_str(&escape(&text[..start]));
    html.push_str(&format!("<{tag}>{}</{tag}>", escape(trimmed)));
    html.push_str(&escape(&text[end..]));
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
