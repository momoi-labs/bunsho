use crate::entries::{Fields, Status};

const MAX_BYTES: usize = 256 * 1024;
const MAX_LINES: usize = 2048;
const MAX_CELLS: usize = 1_000_000;

#[derive(Debug, PartialEq, Eq)]
pub struct Change<T> {
    pub before: T,
    pub after: T,
}

fn changed<T: PartialEq>(before: T, after: T) -> Option<Change<T>> {
    (before != after).then_some(Change { before, after })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Line<'a> {
    Unchanged(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Diff<'a> {
    pub title: Option<Change<&'a str>>,
    pub status: Option<Change<Status>>,
    pub tags: Option<Change<&'a [String]>>,
    pub source_thread: Option<Change<Option<&'a str>>>,
    pub skill_ref: Option<Change<Option<&'a str>>>,
    pub summary: Vec<Line<'a>>,
    pub rationale: Vec<Line<'a>>,
    pub content: Vec<Line<'a>>,
}

pub fn compare<'a>(before: &'a Fields, after: &'a Fields) -> Diff<'a> {
    Diff {
        title: changed(&before.title, &after.title),
        status: changed(before.status, after.status),
        tags: changed(&before.tags, &after.tags),
        source_thread: changed(
            before.source_thread.as_deref(),
            after.source_thread.as_deref(),
        ),
        skill_ref: changed(before.skill_ref.as_deref(), after.skill_ref.as_deref()),
        summary: diff_lines(&before.summary, &after.summary),
        rationale: diff_lines(&before.rationale, &after.rationale),
        content: diff_lines(&before.content, &after.content),
    }
}

pub fn format_tags(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| {
            let tag = tag.replace("\r\n", " ").replace(['\r', '\n'], " ");
            if tag.contains([',', '"']) || tag.trim() != tag {
                format!("\"{}\"", tag.replace('"', "\"\""))
            } else {
                tag
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').take(MAX_LINES + 1).collect()
}

fn line_key(line: &str) -> (&str, bool) {
    match line.strip_suffix('\n') {
        Some(body) => (body.strip_suffix('\r').unwrap_or(body), true),
        None => (line, false),
    }
}

fn diff_lines<'a>(before: &'a str, after: &'a str) -> Vec<Line<'a>> {
    use Line::*;
    if before == after {
        return Vec::new();
    }
    let blocks = || vec![Removed(before), Added(after)];
    if before.len() + after.len() > MAX_BYTES {
        return blocks();
    }
    let old = lines(before);
    let new = lines(after);
    let width = new.len() + 1;
    let cells = (old.len() + 1) * width;
    if old.len().max(new.len()) > MAX_LINES || cells > MAX_CELLS {
        return blocks();
    }
    let left: Vec<_> = old.iter().copied().map(line_key).collect();
    let right: Vec<_> = new.iter().copied().map(line_key).collect();
    if left == right {
        return Vec::new();
    }
    let mut lcs = vec![0u16; cells];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            let k = i * width + j;
            lcs[k] = if left[i] == right[j] {
                lcs[k + width + 1] + 1
            } else {
                lcs[k + width].max(lcs[k + 1])
            };
        }
    }

    let mut result = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        let k = i * width + j;
        if left[i] == right[j] {
            result.push(Unchanged(new[j]));
            i += 1;
            j += 1;
        } else if lcs[k + width] >= lcs[k + 1] {
            result.push(Removed(old[i]));
            i += 1;
        } else {
            result.push(Added(new[j]));
            j += 1;
        }
    }
    result.extend(old[i..].iter().copied().map(Removed));
    result.extend(new[j..].iter().copied().map(Added));
    result
}

#[cfg(test)]
mod tests {
    use super::{Line::*, *};

    fn fields() -> Fields {
        Fields {
            title: "Before".into(),
            status: Status::Active,
            tags: vec!["moon".into()],
            source_thread: Some("thread".into()),
            skill_ref: None,
            summary: String::new(),
            rationale: "old".into(),
            content: "one\r\ntwo\r\nthree".into(),
        }
    }

    #[test]
    fn equal_snapshots_and_equivalent_line_endings_are_empty() {
        let mut after = fields();
        assert_eq!(compare(&fields(), &after), Diff::default());
        after.content = "one\ntwo\nthree".into();
        assert_eq!(compare(&fields(), &after), Diff::default());
        assert_eq!(
            diff_lines("last", "last\n"),
            [Removed("last"), Added("last\n")]
        );
    }

    #[test]
    fn tag_diff_quotes_commas_and_doubles_quotes() {
        assert_eq!(
            format_tags(&["a,b".into(), "c".into(), "a\"b".into()]),
            r#""a,b", c, "a""b""#
        );
    }

    #[test]
    fn metadata_keeps_both_values() {
        let before = fields();
        let after = Fields {
            title: "After".into(),
            status: Status::Superseded,
            tags: vec!["sun".into()],
            source_thread: None,
            skill_ref: Some("skill".into()),
            ..fields()
        };
        let diff = compare(&before, &after);
        assert_eq!(
            diff.title.unwrap(),
            Change {
                before: "Before",
                after: "After"
            }
        );
        assert_eq!(diff.status.unwrap().after, Status::Superseded);
        let tags = diff.tags.unwrap();
        assert_eq!(tags.before, ["moon"]);
        assert_eq!(tags.after, ["sun"]);
        assert_eq!(diff.source_thread.unwrap().after, None);
        assert_eq!(diff.skill_ref.unwrap().after, Some("skill"));
    }

    #[test]
    fn changes_preserve_context_and_handle_empty_fields() {
        let before = fields();
        let after = Fields {
            summary: "new".into(),
            rationale: String::new(),
            content: "one\ninserted\nthree".into(),
            ..fields()
        };
        let diff = compare(&before, &after);
        assert_eq!(diff.summary, [Added("new")]);
        assert_eq!(diff.rationale, [Removed("old")]);
        assert_eq!(
            diff.content,
            [
                Unchanged("one\n"),
                Removed("two\r\n"),
                Added("inserted\n"),
                Unchanged("three")
            ]
        );
    }

    #[test]
    fn each_budget_falls_back_to_borrowed_blocks() {
        for (old, new) in [
            ("a".repeat(MAX_BYTES), "b".into()),
            ("a\n".repeat(MAX_LINES + 1), "b".into()),
            ("a\n".repeat(1000), "b\n".repeat(1000)),
        ] {
            assert_eq!(diff_lines(&old, &new), [Removed(&old), Added(&new)]);
        }
    }
}
