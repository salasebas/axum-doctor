use camino::Utf8Path;

use crate::SourceSpan;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Dockerfile runs debug build",
        category: Category::Deployment,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["deployment", "docker"],
        explanation: "Reports Dockerfiles that run or build debug artifacts.",
        remediation: "Build and run release artifacts in Docker images intended for deployment.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, path: &Utf8Path, text: &str) -> Vec<Diagnostic> {
    let lines: Vec<_> = text
        .lines()
        .enumerate()
        .map(|(index, text)| Line {
            number: index + 1,
            text: text.trim_end(),
        })
        .filter(|line| !line.text.is_empty() && !line.text.trim_start().starts_with('#'))
        .collect();

    lines
        .split_inclusive(|line| !line.text.ends_with('\\'))
        .flat_map(debug_builds)
        .map(|line| {
            let line_number = line.number;
            metadata
                .diagnostic_builder()
                .span(SourceSpan::new(path, line_number, 1))
                .message("Dockerfile appears to run a debug cargo build.")
                .evidence("dockerfile", line.text.trim())
                .help("Use `cargo build --release` or another optimized production build path.")
                .fingerprint(format!("{}:{path}:{line_number}", metadata.id))
                .build()
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Line<'src> {
    number: usize,
    text: &'src str,
}

fn debug_builds<'src>(instruction: &[Line<'src>]) -> Vec<Line<'src>> {
    let mut chars = instruction
        .iter()
        .flat_map(|&line| {
            let text = line.text.strip_suffix('\\').unwrap_or(line.text);
            text.chars().map(move |ch| (line, ch))
        })
        .skip_while(|(_, ch)| ch.is_whitespace())
        .peekable();
    let keyword: String = chars
        .by_ref()
        .take_while(|(_, ch)| !ch.is_whitespace())
        .map(|(_, ch)| ch)
        .collect();
    if !keyword.eq_ignore_ascii_case("RUN") {
        return Vec::new();
    }

    let mut builds = Vec::new();
    let mut command = Vec::new();
    while let Some(&(line, ch)) = chars.peek() {
        match ch {
            '#' => break,
            '>' | '<' => {
                chars.next();
                chars.next_if(|&(_, next)| next == '&' || next == ch);
                while chars.next_if(|&(_, next)| next.is_whitespace()).is_some() {}
                shell_word(&mut chars);
            }
            '&' | '|' | ';' => {
                chars.next();
                if ch == '&' && matches!(chars.peek(), Some((_, '>'))) {
                    continue;
                }
                builds.extend(debug_build_line(&command));
                command.clear();
            }
            ch if ch.is_whitespace() => {
                chars.next();
            }
            _ => {
                let word = shell_word(&mut chars);
                let is_descriptor = matches!(chars.peek(), Some((_, '<' | '>')))
                    && word.bytes().all(|b| b.is_ascii_digit());
                if !is_descriptor {
                    command.push((line, word));
                }
            }
        }
    }
    builds.extend(debug_build_line(&command));
    builds.dedup_by_key(|line| line.number);
    builds
}

fn shell_word<'src>(
    chars: &mut std::iter::Peekable<impl Iterator<Item = (Line<'src>, char)>>,
) -> String {
    let mut word = String::new();
    let mut quote = None;
    while let Some(&(_, ch)) = chars.peek() {
        if quote.is_none() && (ch.is_whitespace() || matches!(ch, '&' | '|' | ';' | '<' | '>')) {
            break;
        }
        chars.next();
        match ch {
            '\\' if quote != Some('\'') => {
                if let Some((_, escaped)) = chars.next() {
                    word.push(escaped);
                }
            }
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            _ if quote == Some(ch) => quote = None,
            _ => word.push(ch),
        }
    }
    word
}

fn debug_build_line<'src>(command: &[(Line<'src>, String)]) -> Option<Line<'src>> {
    let mut words = command
        .iter()
        .skip_while(|(_, word)| word.starts_with("--") || word.contains('=') || word == "env");
    let (line, executable) = words.next()?;
    if Utf8Path::new(executable).file_name() != Some("cargo") || words.next()?.1 != "build" {
        return None;
    }
    let mut args = words.map(|(_, word)| word.as_str());
    while let Some(arg) = args.next() {
        match arg {
            _ if is_release_flag(arg) => return None,
            "--profile" if args.next() != Some("dev") => return None,
            _ if arg.starts_with("--profile=") && arg != "--profile=dev" => return None,
            _ => {}
        }
    }
    Some(*line)
}

fn is_release_flag(arg: &str) -> bool {
    arg == "--release"
        || arg
            .strip_prefix('-')
            .is_some_and(|flags| flags.trim_start_matches(['q', 'v']).starts_with('r'))
}
