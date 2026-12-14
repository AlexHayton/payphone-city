//! The About screen's text: how the game was made (`docs/ABOUT.md`), our
//! licence, the third-party notices, the Windy City music credits, and the
//! Rust crates in the build under their licences, with links to the licence
//! texts (`tools/crate-notices.sh` lists them; a build without the list says
//! so). It is shown as styled lines with inline clickable links, wrapped to
//! the screen.
//!
//! Desktop and Android compile the text in. The web build leaves it out of
//! its bundle: `tools/web/build.sh` puts it in a module of its own, which
//! the page imports the first time About opens ([`load`]).

use std::sync::OnceLock;

#[cfg(not(target_arch = "wasm32"))]
const STORY: &str = include_str!("../../../docs/ABOUT.md");
#[cfg(not(target_arch = "wasm32"))]
const LICENSE: &str = include_str!("../../../LICENSE");
#[cfg(not(target_arch = "wasm32"))]
const THIRD_PARTY: &str = include_str!("../../../THIRD-PARTY.md");
#[cfg(not(target_arch = "wasm32"))]
const MUSIC: &str = include_str!("../../../campaigns/windy_city/src/music/CREDITS.md");
#[cfg(not(target_arch = "wasm32"))]
const CRATES: &str = include_str!(concat!(env!("OUT_DIR"), "/crates.md"));

/// The texts the About screen is made of, in order.
pub struct Texts {
    /// How the game came about (`docs/ABOUT.md`).
    pub story: String,
    pub license: String,
    pub third_party: String,
    pub music: String,
    /// `tools/crate-notices.sh`'s list.
    pub crates: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// A document's name.
    Title,
    Heading,
    Text,
    /// Licence text and the like, kept as written.
    Code,
}

/// Where a link in the About screen goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Scroll to the line with this anchor name.
    Anchor(String),
    /// Open this web address in the system browser / a new tab.
    Url(String),
}

/// A run of text on a line, optionally a clickable link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub link: Option<Target>,
}

impl Span {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            link: None,
        }
    }

    fn linked(text: impl Into<String>, target: Target) -> Self {
        Self {
            text: text.into(),
            link: Some(target),
        }
    }
}

/// A paragraph, heading or line of licence text, before wrapping.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    style: Style,
    spans: Vec<Span>,
    /// The name a [`Target::Anchor`] link goes to.
    anchor: Option<String>,
}

impl Block {
    fn new(style: Style, text: impl Into<String>) -> Self {
        let text = text.into();
        let spans = if text.is_empty() {
            Vec::new()
        } else {
            vec![Span::plain(text)]
        };
        Self {
            style,
            spans,
            anchor: None,
        }
    }

    fn spans(style: Style, spans: Vec<Span>) -> Self {
        Self {
            style,
            spans,
            anchor: None,
        }
    }

    fn link(text: impl Into<String>, to: Target) -> Self {
        Self::spans(Style::Text, vec![Span::linked(text, to)])
    }

    fn anchored(mut self, name: impl Into<String>) -> Self {
        self.anchor = Some(name.into());
        self
    }

    fn is_empty(&self) -> bool {
        self.spans.iter().all(|s| s.text.is_empty())
    }

    fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn char_len(&self) -> usize {
        self.spans.iter().map(|s| s.text.chars().count()).sum()
    }
}

/// One line on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub style: Style,
    pub spans: Vec<Span>,
    /// Set on the first line of a block a [`Target::Anchor`] link goes to.
    pub anchor: Option<String>,
}

impl Line {
    /// All text on the line, without link targets.
    #[cfg(test)]
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// The line that `anchor` names.
pub fn find(lines: &[Line], anchor: &str) -> Option<usize> {
    lines
        .iter()
        .position(|l| l.anchor.as_deref() == Some(anchor))
}

/// The documents, once there: always natively, once loaded on the web.
static BLOCKS: OnceLock<Vec<Block>> = OnceLock::new();

/// Every text, as blocks: the story, our licence, the third-party notices,
/// the music credits and the crate list.
fn document(t: &Texts) -> Vec<Block> {
    let mut out = vec![Block::new(
        Style::Title,
        format!("Payphone City {}", env!("CARGO_PKG_VERSION")),
    )];
    blank(&mut out);
    markdown(&t.story, &mut out);
    blank(&mut out);
    blank(&mut out);
    out.push(Block::new(Style::Title, "Licence"));
    blank(&mut out);
    for line in t.license.lines() {
        out.push(Block::new(Style::Code, line.trim_end()));
    }
    for doc in [&t.third_party, &t.music] {
        blank(&mut out);
        blank(&mut out);
        markdown(doc, &mut out);
    }
    blank(&mut out);
    blank(&mut out);
    crate_list(&t.crates, &mut out);
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn blocks() -> Option<&'static [Block]> {
    Some(BLOCKS.get_or_init(|| {
        document(&Texts {
            story: STORY.into(),
            license: LICENSE.into(),
            third_party: THIRD_PARTY.into(),
            music: MUSIC.into(),
            crates: CRATES.into(),
        })
    }))
}

#[cfg(target_arch = "wasm32")]
fn blocks() -> Option<&'static [Block]> {
    BLOCKS.get().map(Vec::as_slice)
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// A load is under way.
    static LOADING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Why the last load failed; the next [`load`] tries again.
    static FAILED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Fetch the text, if it is not here yet: the web page imports its module.
/// Natively it is always here.
pub fn load() {
    #[cfg(target_arch = "wasm32")]
    if BLOCKS.get().is_none() && !LOADING.replace(true) {
        FAILED.set(None);
        crate::web::load_notices(|result| {
            LOADING.set(false);
            match result {
                Ok(texts) => {
                    let _ = BLOCKS.set(document(&texts));
                }
                Err(e) => {
                    log::warn!("About: {e}");
                    FAILED.set(Some(e));
                }
            }
        });
    }
}

/// The About screen's text, as far as it has come.
pub enum Notices {
    Ready(Vec<Line>),
    Loading,
    /// The web page could not import the text.
    #[cfg(target_arch = "wasm32")]
    Failed(String),
}

fn blank(out: &mut Vec<Block>) {
    if out.last().is_some_and(|b| !b.is_empty()) {
        out.push(Block::new(Style::Text, ""));
    }
}

/// One licence text from `tools/notices/crates.hbs`, and the crates under it.
struct LicenceText {
    /// Its SPDX id.
    id: String,
    name: String,
    crates: Vec<String>,
    text: Vec<String>,
}

/// The crate list: its introduction, then each licence with the crates under
/// it and a link to its text, then the texts. Crates often carry their own
/// copy of a licence (with their own copyright line), so one licence can
/// have many texts, each shown with the crates it came from.
fn crate_list(md: &str, out: &mut Vec<Block>) {
    let first = md.find("\n## ").map_or(md.len(), |i| i + 1);
    markdown(&md[..first], out);

    let mut texts: Vec<LicenceText> = Vec::new();
    let mut fenced = false;
    for line in md[first..].lines() {
        let line = line.trim_end();
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if let Some(t) = texts.last_mut()
            && fenced
        {
            t.text.push(line.to_string());
        } else if let Some(head) = line.strip_prefix("## ") {
            // "Name [id]", or a bare name.
            let (name, id) = match head.rsplit_once(" [") {
                Some((name, id)) if id.ends_with(']') => (name, id.trim_end_matches(']')),
                _ => (head, head),
            };
            texts.push(LicenceText {
                id: id.to_string(),
                name: name.to_string(),
                crates: Vec::new(),
                text: Vec::new(),
            });
        } else if let (Some(t), Some(item)) = (texts.last_mut(), line.strip_prefix("- ")) {
            t.crates.push(item.trim().to_string());
        }
    }
    for t in &mut texts {
        // Trim the blank lines around a text.
        while t.text.first().is_some_and(|l| l.trim().is_empty()) {
            t.text.remove(0);
        }
        while t.text.last().is_some_and(|l| l.trim().is_empty()) {
            t.text.pop();
        }
    }

    // Each licence: its texts and every crate under it, most-used first.
    struct Licence<'a> {
        name: &'a str,
        id: &'a str,
        texts: Vec<&'a LicenceText>,
        crates: Vec<&'a str>,
    }
    let by_name = |c: &&str| c.to_ascii_lowercase();
    let mut licences: Vec<Licence> = Vec::new();
    for t in &texts {
        match licences.iter_mut().find(|l| l.id == t.id) {
            Some(l) => l.texts.push(t),
            None => licences.push(Licence {
                name: &t.name,
                id: &t.id,
                texts: vec![t],
                crates: Vec::new(),
            }),
        }
    }
    for l in &mut licences {
        l.crates = l
            .texts
            .iter()
            .flat_map(|t| t.crates.iter().map(String::as_str))
            .collect();
        l.crates.sort_unstable_by_key(by_name);
        l.crates.dedup();
    }
    licences.sort_by_key(|l| std::cmp::Reverse(l.crates.len()));

    for l in &licences {
        out.push(Block::new(Style::Heading, l.name).anchored(format!("list-{}", l.id)));
        blank(out);
        let count = match l.crates.len() {
            1 => "1 crate".to_string(),
            n => format!("{n} crates"),
        };
        out.push(Block::new(
            Style::Text,
            format!("{count}: {}.", l.crates.join(", ")),
        ));
        blank(out);
        let link = match l.texts.len() {
            1 => format!("Read the {} text", l.name),
            n => format!(
                "Read the {} texts ({n} copies, from different crates)",
                l.name
            ),
        };
        out.push(Block::link(
            link,
            Target::Anchor(format!("licence-{}", l.id)),
        ));
        blank(out);
        blank(out);
    }

    if licences.is_empty() {
        return;
    }
    out.push(Block::new(Style::Heading, "Licence texts"));
    blank(out);
    for l in &licences {
        out.push(Block::new(Style::Heading, l.name).anchored(format!("licence-{}", l.id)));
        blank(out);
        out.push(Block::link(
            "Back to the crate list",
            Target::Anchor(format!("list-{}", l.id)),
        ));
        blank(out);
        for t in &l.texts {
            let mut crates: Vec<&str> = t.crates.iter().map(String::as_str).collect();
            crates.sort_unstable_by_key(by_name);
            out.push(Block::new(
                Style::Text,
                format!("From {}:", crates.join(", ")),
            ));
            blank(out);
            out.extend(t.text.iter().map(|l| Block::new(Style::Code, l.as_str())));
            blank(out);
            blank(out);
        }
    }
}

/// Markdown, lightly undone: headings, paragraphs and list items joined
/// for rewrapping, tables as one line a row, fenced blocks kept as written.
fn markdown(md: &str, out: &mut Vec<Block>) {
    let mut fenced = false;
    // Raw markdown of the paragraph or list item being joined across lines.
    let mut pending: Option<(bool, String)> = None;
    let flush = |pending: &mut Option<(bool, String)>, out: &mut Vec<Block>| {
        if let Some((bullet, raw)) = pending.take() {
            let mut spans = Vec::new();
            if bullet {
                push_span(&mut spans, "• ".to_string(), None);
            }
            for span in inline(&raw) {
                push_span(&mut spans, span.text, span.link);
            }
            out.push(Block::spans(Style::Text, spans));
        }
    };

    for raw in md.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            flush(&mut pending, out);
            fenced = !fenced;
            continue;
        }
        if fenced {
            out.push(Block::new(Style::Code, line));
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            flush(&mut pending, out);
            blank(out);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            flush(&mut pending, out);
            let style = if rest.starts_with('#') {
                Style::Heading
            } else {
                Style::Title
            };
            blank(out);
            let spans = inline(rest.trim_start_matches('#').trim());
            let heading_text: String = spans.iter().map(|s| s.text.as_str()).collect();
            let heading_slug = slug(&heading_text);
            let mut block = Block::spans(style, spans);
            if !heading_slug.is_empty()
                && !out
                    .iter()
                    .any(|b| b.anchor.as_deref() == Some(heading_slug.as_str()))
            {
                block = block.anchored(heading_slug);
            }
            out.push(block);
            blank(out);
            continue;
        }
        if trimmed.starts_with('|') {
            flush(&mut pending, out);
            let cells: Vec<&str> = trimmed
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            let rule = cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':')));
            if !rule {
                let mut spans = Vec::new();
                for (i, cell) in cells.iter().enumerate() {
                    if i > 0 {
                        push_span(&mut spans, " · ".to_string(), None);
                    }
                    for span in inline(cell) {
                        push_span(&mut spans, span.text, span.link);
                    }
                }
                out.push(Block::spans(Style::Text, spans));
            }
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            flush(&mut pending, out);
            pending = Some((true, item.to_string()));
            continue;
        }
        match &mut pending {
            Some((_, text)) => {
                text.push(' ');
                text.push_str(trimmed);
            }
            None => {
                pending = Some((false, trimmed.to_string()));
            }
        }
    }
    flush(&mut pending, out);
}

/// GitHub-style heading slug for in-document `#anchor` links.
fn slug(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_dash = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, ' ' | '-' | '_') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn push_span(out: &mut Vec<Span>, text: String, link: Option<Target>) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.link == link
    {
        last.text.push_str(&text);
    } else {
        out.push(Span { text, link });
    }
}

/// Inline Markdown as clickable spans: emphasis and code marks dropped from
/// visible text, web links kept concise with their URL target, `#anchor`
/// links kept as internal jumps, and relative file links shown as plain text.
fn inline(s: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find(['[', '<']) {
        push_span(&mut out, rest[..start].replace(['*', '`'], ""), None);
        let tail = &rest[start..];
        if tail.starts_with('<')
            && let Some(end) = tail.find('>')
        {
            let url = &tail[1..end];
            if url.starts_with("https://") || url.starts_with("http://") {
                let label = url
                    .strip_prefix("https://")
                    .or_else(|| url.strip_prefix("http://"))
                    .unwrap_or(url)
                    .trim_end_matches('/');
                let label = if label.is_empty() { url } else { label };
                push_span(
                    &mut out,
                    label.to_string(),
                    Some(Target::Url(url.to_string())),
                );
                rest = &tail[end + 1..];
                continue;
            }
        }
        if tail.starts_with('[')
            && let Some(mid) = tail.find("](")
            && !tail[1..mid].contains('[')
            && let Some(end) = tail[mid..].find(')')
        {
            let text = tail[1..mid].replace(['*', '`'], "");
            let dest = &tail[mid + 2..mid + end];
            let target = if dest.starts_with("https://") || dest.starts_with("http://") {
                Some(Target::Url(dest.to_string()))
            } else if let Some(anchor) = dest.strip_prefix('#')
                && !anchor.is_empty()
            {
                Some(Target::Anchor(anchor.to_string()))
            } else {
                None
            };
            push_span(&mut out, text, target);
            rest = &tail[mid + end + 1..];
            continue;
        }
        push_span(&mut out, tail[..1].replace(['*', '`'], ""), None);
        rest = &tail[1..];
    }
    push_span(&mut out, rest.replace(['*', '`'], ""), None);
    out
}

/// The sections the About screen can jump to, in order: each starts at a
/// [`Style::Title`] line.
pub const SECTIONS: [&str; 5] = ["Story", "Licence", "Notices", "Music", "Crates"];

/// Reject anything other than a plain `http://` or `https://` web address.
pub fn validate_http_url(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!("Refusing to open non-HTTP URL: {url}"));
    }
    if url.chars().any(char::is_control) {
        return Err("Refusing to open URL containing control characters.".to_string());
    }
    Ok(())
}

/// Every document as lines at most `cols` characters wide.
pub fn lines(cols: usize) -> Notices {
    if let Some(blocks) = blocks() {
        return Notices::Ready(layout(blocks, cols.max(20)));
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(e) = FAILED.with_borrow(Clone::clone) {
        return Notices::Failed(e);
    }
    Notices::Loading
}

/// Lay `blocks` out `cols` wide. Licence text keeps its own line breaks
/// where they fit; a paragraph of it that does not (its lines run on, at
/// one indent) is joined and rewrapped.
fn layout(blocks: &[Block], cols: usize) -> Vec<Line> {
    let indent = |s: &str| s.len() - s.trim_start().len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < blocks.len() {
        let b = &blocks[i];
        let mut end = i + 1;
        if b.style == Style::Code && !b.is_empty() && b.anchor.is_none() {
            let b_indent = indent(&b.plain_text());
            while end < blocks.len()
                && blocks[end].style == Style::Code
                && !blocks[end].is_empty()
                && blocks[end].anchor.is_none()
                && indent(&blocks[end].plain_text()) == b_indent
            {
                end += 1;
            }
        }
        let run = &blocks[i..end];
        let wrapped: Vec<Vec<Span>> = if run.len() > 1 {
            if run.iter().any(|b| b.char_len() > cols) {
                let first_text = b.plain_text();
                let joined = run
                    .iter()
                    .map(|b| b.plain_text())
                    .map(|s| s.trim().to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                let text = format!("{}{joined}", " ".repeat(indent(&first_text)));
                wrap_spans(&[Span::plain(text)], cols)
            } else {
                run.iter().map(|b| b.spans.clone()).collect()
            }
        } else {
            wrap_spans(&b.spans, cols)
        };
        out.extend(wrapped.into_iter().enumerate().map(|(n, spans)| Line {
            style: b.style,
            spans,
            anchor: b.anchor.clone().filter(|_| n == 0),
        }));
        i = end;
    }
    out
}

/// Break `spans` at spaces into lines of at most `cols` characters (a
/// longer word is cut), continuing at its indent, or under a bullet's text,
/// while preserving each character's optional link target.
fn wrap_spans(spans: &[Span], cols: usize) -> Vec<Vec<Span>> {
    if spans.is_empty() {
        return vec![Vec::new()];
    }
    let total: usize = spans.iter().map(|s| s.text.chars().count()).sum();
    if total <= cols {
        return vec![spans.to_vec()];
    }

    let mut targets: Vec<Target> = Vec::new();
    let mut chars: Vec<(char, Option<usize>)> = Vec::with_capacity(total);
    for span in spans {
        let tag = span.link.as_ref().map(|t| {
            let idx = targets.len();
            targets.push(t.clone());
            idx
        });
        for ch in span.text.chars() {
            chars.push((ch, tag));
        }
    }

    let lead = chars.iter().take_while(|(ch, _)| *ch == ' ').count();
    let bullet = chars.get(lead).is_some_and(|(ch, _)| *ch == '•')
        && chars.get(lead + 1).is_some_and(|(ch, _)| *ch == ' ');
    let cont_indent = (lead + if bullet { 2 } else { 0 }).min(cols / 2);

    let mut lines: Vec<Vec<(char, Option<usize>)>> = Vec::new();
    let mut cur: Vec<(char, Option<usize>)> = chars[..lead].to_vec();
    let mut empty = true;
    let mut i = lead;
    while i < chars.len() {
        let mut space_tag = None;
        while i < chars.len() && chars[i].0 == ' ' {
            space_tag = chars[i].1;
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let word_start = i;
        while i < chars.len() && chars[i].0 != ' ' {
            i += 1;
        }
        let mut word = &chars[word_start..i];
        if !empty && cur.len() + 1 + word.len() > cols {
            lines.push(std::mem::replace(&mut cur, vec![(' ', None); cont_indent]));
            empty = true;
        }
        if !empty {
            cur.push((' ', space_tag));
        }
        // A word longer than a whole line goes in pieces.
        while cur.len() + word.len() > cols {
            let room = cols.saturating_sub(cur.len()).max(1);
            let cut = room.min(word.len());
            cur.extend_from_slice(&word[..cut]);
            lines.push(std::mem::replace(&mut cur, vec![(' ', None); cont_indent]));
            word = &word[cut..];
        }
        cur.extend_from_slice(word);
        empty = false;
    }
    lines.push(cur);

    lines
        .into_iter()
        .map(|line| {
            let mut out = Vec::new();
            let mut run = String::new();
            let mut run_tag: Option<usize> = None;
            let mut started = false;
            for (ch, tag) in line {
                if !started {
                    run.push(ch);
                    run_tag = tag;
                    started = true;
                } else if tag == run_tag {
                    run.push(ch);
                } else {
                    let link = run_tag.map(|idx| targets[idx].clone());
                    push_span(&mut out, std::mem::take(&mut run), link);
                    run.push(ch);
                    run_tag = tag;
                }
            }
            if started {
                let link = run_tag.map(|idx| targets[idx].clone());
                push_span(&mut out, run, link);
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(md: &str) -> Vec<(Style, String)> {
        let mut out = Vec::new();
        markdown(md, &mut out);
        out.into_iter().map(|b| (b.style, b.plain_text())).collect()
    }

    fn wrap_text(text: &str, cols: usize) -> Vec<String> {
        wrap_spans(&[Span::plain(text)], cols)
            .into_iter()
            .map(|spans| spans.into_iter().map(|s| s.text).collect())
            .collect()
    }

    #[test]
    fn markdown_becomes_plain_paragraphs() {
        let md = "# Title\n\nSome **bold** text that\ncontinues here, see [the site](https://example.com) and [a file](docs/x.md).\n\n## Part\n\n- one item\n  that wraps\n- two `code`\n\n| A | B |\n| :--- | :--- |\n| x | <https://y.org> |\n\n```\n  kept   as is\n```\n";
        let t = |s: &str| (Style::Text, s.to_string());
        assert_eq!(
            texts(md),
            vec![
                (Style::Title, "Title".into()),
                t(""),
                t("Some bold text that continues here, see the site and a file."),
                t(""),
                (Style::Heading, "Part".into()),
                t(""),
                t("• one item that wraps"),
                t("• two code"),
                t(""),
                t("A · B"),
                t("x · y.org"),
                t(""),
                (Style::Code, "  kept   as is".into()),
            ]
        );
    }

    #[test]
    fn inline_parses_web_anchor_and_file_links() {
        assert_eq!(
            inline(
                "See [below](#windy-city-radio-music), [the site](https://example.com/a*b), <https://github.com/codenamecpp/carnage3d/>, [not a link] then [ok](https://ok.test), and [file](docs/x.md)."
            ),
            vec![
                Span::plain("See "),
                Span::linked("below", Target::Anchor("windy-city-radio-music".into())),
                Span::plain(", "),
                Span::linked("the site", Target::Url("https://example.com/a*b".into())),
                Span::plain(", "),
                Span::linked(
                    "github.com/codenamecpp/carnage3d",
                    Target::Url("https://github.com/codenamecpp/carnage3d/".into()),
                ),
                Span::plain(", [not a link] then "),
                Span::linked("ok", Target::Url("https://ok.test".into())),
                Span::plain(", and file."),
            ]
        );
    }

    #[test]
    fn wrapping_keeps_indents_and_bullets() {
        assert_eq!(wrap_text("short", 20), vec!["short"]);
        assert_eq!(
            wrap_text("• one two three four", 10),
            vec!["• one two", "  three", "  four"]
        );
        assert_eq!(
            wrap_text("    aaa bbb ccc", 10),
            vec!["    aaa", "    bbb", "    ccc"]
        );
        assert_eq!(wrap_text("abcdefghijkl", 5), vec!["abcde", "fghij", "kl"]);
    }

    #[test]
    fn wrapping_preserves_inline_links_and_keeps_punctuation_attached() {
        let cc = Target::Url("https://creativecommons.org/licenses/by-sa/3.0/".into());
        let spans = vec![
            Span::plain("• See "),
            Span::linked("Free Music Archive", cc.clone()),
            Span::plain("."),
        ];
        assert_eq!(
            wrap_spans(&spans, 16),
            vec![
                vec![
                    Span::plain("• See "),
                    Span::linked("Free Music", cc.clone())
                ],
                vec![
                    Span::plain("  "),
                    Span::linked("Archive", cc.clone()),
                    Span::plain("."),
                ],
            ]
        );
    }

    #[test]
    fn licence_text_reflows_only_where_it_does_not_fit() {
        let code = |s: &str| Block::new(Style::Code, s);
        let text = [
            code("aaa bbb ccc"),
            code("ddd"),
            code(""),
            code("  x y"),
            code("  z"),
        ];
        let shown = |cols| -> Vec<String> {
            layout(&text, cols)
                .into_iter()
                .map(|l| l.plain_text())
                .collect()
        };
        assert_eq!(shown(20), vec!["aaa bbb ccc", "ddd", "", "  x y", "  z"]);
        assert_eq!(shown(8), vec!["aaa bbb", "ccc ddd", "", "  x y", "  z"]);
    }

    #[test]
    fn every_document_is_there() {
        let Notices::Ready(lines) = lines(80) else {
            panic!("compiled in natively");
        };
        let all: Vec<String> = lines.iter().map(Line::plain_text).collect();
        for want in [
            "Payphone City",
            "How it was made",
            "MIT License",
            "Third-party notices",
            "Windy City radio: music credits",
            "Rust crates",
        ] {
            assert!(all.iter().any(|l| l.starts_with(want)), "{want} missing");
        }
        assert!(all.iter().all(|l| l.chars().count() <= 80));
        assert!(
            all.iter().all(|l| !l.contains("(https://")),
            "found raw long-form URL in parentheses"
        );
        let titles = lines.iter().filter(|l| l.style == Style::Title).count();
        assert_eq!(titles, SECTIONS.len(), "one title a section");

        let mut saw_carnage = false;
        let mut saw_rars = false;
        let mut saw_cc = false;
        let mut saw_below = false;
        for line in &lines {
            for span in &line.spans {
                match &span.link {
                    Some(Target::Anchor(to)) => {
                        assert!(find(&lines, to).is_some(), "{} goes nowhere", span.text);
                        if span.text == "below" && to == "windy-city-radio-music" {
                            saw_below = true;
                        }
                    }
                    Some(Target::Url(url)) => {
                        assert!(
                            validate_http_url(url).is_ok(),
                            "invalid URL target on {:?}: {url}",
                            span.text
                        );
                        if span.text == "github.com/codenamecpp/carnage3d"
                            && url == "https://github.com/codenamecpp/carnage3d"
                        {
                            saw_carnage = true;
                        }
                        if span.text == "rars" && url == "https://github.com/bitplane/rars" {
                            saw_rars = true;
                        }
                        if span.text == "CC BY-SA 3.0"
                            && url == "https://creativecommons.org/licenses/by-sa/3.0/"
                        {
                            saw_cc = true;
                        }
                    }
                    None => {}
                }
            }
        }
        assert!(saw_carnage, "Carnage3D link missing");
        assert!(saw_rars, "rars link missing");
        assert!(saw_cc, "CC BY-SA 3.0 link missing");
        assert!(saw_below, "below anchor link missing");
    }

    #[test]
    fn crates_are_listed_under_their_licence_with_links_to_its_texts() {
        let md = "# Rust crates\n\nIntro.\n\n## MIT License [MIT]\n\n- b 1.0\n- a 2.0\n\n```\n\nMIT text one\n\n```\n\n## Zlib License [Zlib]\n\n- z 1\n\n```\nZlib text\n```\n\n## MIT License [MIT]\n\n- c 3\n\n```\nMIT text two\n```\n";
        let mut out = Vec::new();
        crate_list(md, &mut out);
        let shown: Vec<(Style, String, Option<&str>, Option<Target>)> = out
            .iter()
            .filter(|b| !b.is_empty())
            .map(|b| {
                let link = b.spans.iter().find_map(|s| s.link.clone());
                (b.style, b.plain_text(), b.anchor.as_deref(), link)
            })
            .collect();
        use Style::*;
        let anc = |s: &str| Some(Target::Anchor(s.into()));
        assert_eq!(
            shown,
            vec![
                (Title, "Rust crates".into(), Some("rust-crates"), None),
                (Text, "Intro.".into(), None, None),
                (Heading, "MIT License".into(), Some("list-MIT"), None),
                (Text, "3 crates: a 2.0, b 1.0, c 3.".into(), None, None),
                (
                    Text,
                    "Read the MIT License texts (2 copies, from different crates)".into(),
                    None,
                    anc("licence-MIT")
                ),
                (Heading, "Zlib License".into(), Some("list-Zlib"), None),
                (Text, "1 crate: z 1.".into(), None, None),
                (
                    Text,
                    "Read the Zlib License text".into(),
                    None,
                    anc("licence-Zlib")
                ),
                (Heading, "Licence texts".into(), None, None),
                (Heading, "MIT License".into(), Some("licence-MIT"), None),
                (Text, "Back to the crate list".into(), None, anc("list-MIT")),
                (Text, "From a 2.0, b 1.0:".into(), None, None),
                (Code, "MIT text one".into(), None, None),
                (Text, "From c 3:".into(), None, None),
                (Code, "MIT text two".into(), None, None),
                (Heading, "Zlib License".into(), Some("licence-Zlib"), None),
                (
                    Text,
                    "Back to the crate list".into(),
                    None,
                    anc("list-Zlib")
                ),
                (Text, "From z 1:".into(), None, None),
                (Code, "Zlib text".into(), None, None),
            ]
        );
    }
}
