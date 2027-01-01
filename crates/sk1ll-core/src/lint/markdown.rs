//! What a Markdown file refers to: the links and images it renders, the
//! paths its inline code and shell commands mention, and its prose as words.
use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

pub(crate) enum Reference {
    /// The target of a link or image, as written (backslashes and entities
    /// resolved, percent-encoding not).
    Link(String),
    /// A word of inline code or of a shell command.
    Word(String),
}

/// The `---` frontmatter a file starts with. Harnesses don't mind spaces
/// after the dashes, so neither does this.
pub(crate) enum Frontmatter<'a> {
    Missing,
    Unterminated,
    Found { yaml: &'a str, body: usize },
}

pub(crate) fn frontmatter(text: &str) -> Frontmatter<'_> {
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim() == "---") else { return Frontmatter::Missing };
    let mut end = first.len();
    for line in lines {
        if line.trim() == "---" {
            return Frontmatter::Found { yaml: &text[first.len()..end], body: end + line.len() };
        }
        end += line.len();
    }
    Frontmatter::Unterminated
}

fn body_of(text: &str) -> usize {
    match frontmatter(text) {
        Frontmatter::Found { body, .. } => body,
        _ => 0,
    }
}

/// What the body of `text` refers to, with the 1-based line of each.
pub(crate) fn references(text: &str) -> Vec<(usize, Reference)> {
    let body = body_of(text);
    let newlines: Vec<usize> = text.match_indices('\n').map(|(at, _)| at).collect();
    let line_at = |offset: usize| newlines.partition_point(|newline| *newline < body + offset) + 1;
    let mut found = Vec::new();
    let mut words = |code: &str, range: Range<usize>| {
        for (n, line) in code.lines().enumerate() {
            let words = line.split_whitespace().map(|word| Reference::Word(word.into()));
            found.extend(words.map(|word| (line_at(range.start) + n, word)));
        }
    };
    let mut links = Vec::new();
    let mut in_link = 0;
    let mut in_commands = false;
    // Footnotes, so that `[^1]: text` isn't taken for a link's target.
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    for (event, range) in Parser::new_ext(&text[body..], options).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { link_type, dest_url, .. } | Tag::Image { link_type, dest_url, .. }) => {
                in_link += 1;
                if !matches!(link_type, LinkType::Autolink | LinkType::Email) {
                    links.push((line_at(range.start), Reference::Link(dest_url.into_string())));
                }
            }
            Event::End(TagEnd::Link | TagEnd::Image) => in_link -= 1,
            // A link's text is a label; its target is what counts.
            Event::Code(code) if in_link == 0 => words(&code, range),
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                let language = info.split([' ', ',', '{']).next().unwrap_or_default().to_ascii_lowercase();
                in_commands = matches!(language.as_str(), "sh" | "bash" | "zsh" | "shell" | "console");
            }
            Event::End(TagEnd::CodeBlock) => in_commands = false,
            Event::Text(code) if in_commands => words(&code, range),
            _ => {}
        }
    }
    links.extend(found);
    links
}

/// A part of a Markdown file that is read on its own.
pub(crate) enum Block {
    /// A paragraph, heading, list item or table cell.
    Prose(Vec<Word>),
    /// A fenced block, with the 1-based line its code starts at.
    Fence { language: String, code: String, line: usize },
}

/// A word of prose without the punctuation around it, or one inline code.
pub(crate) struct Word {
    pub(crate) text: String,
    /// 1-based.
    pub(crate) line: usize,
    /// Inline code.
    pub(crate) code: bool,
    /// Set off from the prose around it: inline code, emphasis or quotes.
    pub(crate) marked: bool,
    /// Only a part of a word, as the code in `` `foo`-like ``.
    pub(crate) part: bool,
    /// The punctuation between it and the next word.
    pub(crate) stop: Option<char>,
}

/// The blocks of the body of `text`, without HTML, comments and indented code.
pub(crate) fn blocks(text: &str) -> Vec<Block> {
    let body = body_of(text);
    let newlines: Vec<usize> = text.match_indices('\n').map(|(at, _)| at).collect();
    let line_at = |offset: usize| newlines.partition_point(|newline| *newline < body + offset) + 1;
    let mut blocks = Vec::new();
    let mut prose = Prose::default();
    // Text comes in pieces, and a word can span them.
    let mut run = (String::new(), 0);
    let mut code: Option<Block> = None;
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    for (event, range) in Parser::new_ext(&text[body..], options).into_offset_iter() {
        if let Event::Text(piece) = &event {
            match &mut code {
                Some(Block::Fence { code, line, .. }) => {
                    if code.is_empty() {
                        *line = line_at(range.start);
                    }
                    code.push_str(piece);
                }
                Some(Block::Prose(_)) => {}
                None => {
                    if run.0.is_empty() {
                        run.1 = line_at(range.start);
                    }
                    run.0.push_str(piece);
                }
            }
            continue;
        }
        prose.text(&std::mem::take(&mut run.0), run.1);
        match event {
            Event::Code(text) => prose.code(&text, line_at(range.start)),
            Event::SoftBreak | Event::HardBreak => prose.joined = false,
            Event::Start(Tag::Emphasis | Tag::Strong) => prose.emphasis += 1,
            Event::End(TagEnd::Emphasis | TagEnd::Strong) => prose.emphasis -= 1,
            Event::Start(Tag::Link { .. } | Tag::Image { .. })
            | Event::End(TagEnd::Link | TagEnd::Image)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_) => {}
            Event::Start(Tag::CodeBlock(kind)) => {
                blocks.extend(prose.take());
                code = Some(match kind {
                    CodeBlockKind::Fenced(info) => {
                        let language = info.split([' ', ',', '{']).next().unwrap_or_default().to_ascii_lowercase();
                        Block::Fence { language, code: String::new(), line: line_at(range.start) }
                    }
                    CodeBlockKind::Indented => Block::Prose(Vec::new()),
                });
            }
            Event::End(TagEnd::CodeBlock) => {
                blocks.extend(code.take().filter(|block| matches!(block, Block::Fence { .. })));
            }
            _ => blocks.extend(prose.take()),
        }
    }
    prose.text(&run.0, run.1);
    blocks.extend(prose.take());
    blocks
}

#[derive(Default)]
struct Prose {
    words: Vec<Word>,
    /// No space or line end since the last word.
    joined: bool,
    emphasis: usize,
}

impl Prose {
    fn take(&mut self) -> Option<Block> {
        self.joined = false;
        let words = std::mem::take(&mut self.words);
        (!words.is_empty()).then_some(Block::Prose(words))
    }

    fn code(&mut self, text: &str, line: usize) {
        // `skills/` right before it makes it a part of a path.
        let part = self.joined && self.words.last().is_some_and(|word| word.stop.is_none());
        let word = Word { text: text.trim().into(), line, code: true, marked: true, part, stop: None };
        self.words.push(word);
        self.joined = true;
    }

    fn text(&mut self, text: &str, line: usize) {
        const QUOTES: [char; 6] = ['"', '\'', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}'];
        let outside = |c: char| !c.is_alphanumeric() && !matches!(c, '/' | '-' | '_' | '$' | '@' | '#' | '<' | '>');
        let stop = |text: &str| text.chars().find(|c| !QUOTES.contains(c) && *c != '*');
        for chunk in text.split_inclusive(char::is_whitespace) {
            let joined = std::mem::replace(&mut self.joined, !chunk.ends_with(char::is_whitespace));
            let chunk = chunk.trim();
            if chunk.is_empty() {
                continue;
            }
            let core = chunk.trim_start_matches(outside);
            let (before, core) = (&chunk[..chunk.len() - core.len()], core.trim_end_matches(outside));
            let after = &chunk[before.len() + core.len()..];
            let dash = core.chars().all(|c| matches!(c, '-' | '_'));
            if let Some(last) = self.words.last_mut() {
                last.stop = last.stop.or(stop(before)).or(core.chars().next().filter(|_| dash));
                if joined && before.is_empty() && !core.is_empty() {
                    last.part = true;
                    last.stop = last.stop.or(stop(after));
                    continue;
                }
            }
            if dash {
                continue;
            }
            let quoted = before.ends_with(QUOTES) && after.starts_with(QUOTES);
            self.words.push(Word {
                text: core.into(),
                line,
                code: false,
                marked: quoted || self.emphasis > 0,
                part: false,
                stop: stop(after),
            });
        }
    }
}
