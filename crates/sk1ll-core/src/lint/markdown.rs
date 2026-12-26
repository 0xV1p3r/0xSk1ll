//! What a Markdown file refers to: the links and images it renders, and
//! the paths its inline code and shell commands mention.
use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

pub(super) enum Reference {
    /// The target of a link or image, as written (backslashes and entities
    /// resolved, percent-encoding not).
    Link(String),
    /// A word of inline code or of a shell command.
    Word(String),
}

/// The `---` frontmatter a file starts with. Harnesses don't mind spaces
/// after the dashes, so neither does this.
pub(super) enum Frontmatter<'a> {
    Missing,
    Unterminated,
    Found { yaml: &'a str, body: usize },
}

pub(super) fn frontmatter(text: &str) -> Frontmatter<'_> {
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

/// What the body of `text` refers to, with the 1-based line of each.
pub(super) fn references(text: &str) -> Vec<(usize, Reference)> {
    let body = match frontmatter(text) {
        Frontmatter::Found { body, .. } => body,
        _ => 0,
    };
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
