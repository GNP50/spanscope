//! Markdown list of the calls that the `parallelism` section singles out.

use serde_json::Value;
use spanscope::profile::Profile;

const MAX_CANDIDATES: usize = 10;

/// Keeps profile text inside its table cell: no markup, no line breaks.
fn cell(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\r' | '\n' => output.push(' '),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '&' => output.push_str("&amp;"),
            '|' | '\\' | '`' | '*' | '_' | '[' | ']' => output.extend(['\\', character]),
            _ => output.push(character),
        }
    }
    output
}

/// Section data is a draft JSON payload, so anything missing reads as empty.
fn list<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value[field].as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or("")
}

fn number(value: &Value, field: &str) -> u64 {
    value[field].as_u64().unwrap_or(0)
}

fn millis(nanoseconds: u64) -> String {
    format!("{:.3} ms", nanoseconds as f64 / 1e6)
}

/// The leading candidates, or `None` for a profile without the section.
pub(crate) fn markdown(profile: &Profile) -> Option<String> {
    let section = profile.analysis.sections.get("parallelism")?;
    let groups = list(&section.data, "groups");
    let candidates = groups
        .iter()
        .filter(|group| group["candidate"].as_bool() == Some(true))
        .collect::<Vec<_>>();
    let mut output = String::from("## Calls without an observed data conflict\n\n");
    if candidates.is_empty() {
        output.push_str(
            "No group of calls had enough evidence (at most 5% of its cases in doubt), at least \
             10 observed cases, and an estimated saving above 5% of its runs.\n",
        );
        return Some(output);
    }
    output.push_str(
        "| Calls | Caller | Cases | In doubt | At most saved | Of active time | Shared data |\n",
    );
    output.push_str("| --- | --- | ---: | ---: | ---: | ---: | --- |\n");
    for group in candidates.iter().take(MAX_CANDIDATES) {
        let members = list(group, "members")
            .iter()
            .map(|member| {
                format!(
                    "{}<br><sub>{}:{}</sub>",
                    cell(text(member, "name")),
                    cell(text(member, "file")),
                    number(member, "line"),
                )
            })
            .collect::<Vec<_>>()
            .join("<br>");
        let shared = list(group, "shared_data")
            .iter()
            .map(|datum| cell(text(datum, "name")))
            .collect::<Vec<_>>()
            .join(", ");
        output.push_str(&format!(
            "| {members} | {} | {} | {} | {} | {:.1}% | {} |\n",
            cell(text(group, "parent")),
            number(group, "cases"),
            match (
                number(group, "doubtful_cases"),
                number(group, "doubtful_of")
            ) {
                (0, _) => "none".to_owned(),
                (doubtful, cases) => format!("{doubtful} of {cases}, only probable"),
            },
            millis(number(group, "saved_ns")),
            group["root_share"].as_f64().unwrap_or(0.0) * 100.0,
            if shared.is_empty() { "none" } else { &shared },
        ));
    }
    if candidates.len() > MAX_CANDIDATES {
        output.push_str(&format!(
            "\n{} more candidates are in the report.\n",
            candidates.len() - MAX_CANDIDATES
        ));
    }
    output.push_str(&format!("\n{}\n", cell(&section.explanation)));
    Some(output)
}
