use crate::tui::history::HistoryCell;
use codewhale_localization::{Locale, MessageId, tr};

pub(super) fn groups(
    history: &[HistoryCell],
    locale: Locale,
) -> Vec<(std::ops::Range<usize>, HistoryCell)> {
    let template = tr(locale, MessageId::PermissionsChangedReceipt);
    let Some((prefix, suffix)) = template.split_once("{label}") else {
        return Vec::new();
    };
    fn label<'a>(cell: &'a HistoryCell, prefix: &str, suffix: &str) -> Option<&'a str> {
        let HistoryCell::System { content } = cell else {
            return None;
        };
        let value = content.strip_prefix(prefix)?.strip_suffix(suffix)?;
        (!value.is_empty() && !value.contains(['\n', '\r'])).then_some(value)
    }
    let mut groups = Vec::new();
    let mut cells = history.iter().enumerate().peekable();
    while let Some((start, cell)) = cells.next() {
        let Some(first) = label(cell, prefix, suffix) else {
            continue;
        };
        let mut labels = vec![first];
        while let Some(next) = cells
            .peek()
            .and_then(|(_, cell)| label(cell, prefix, suffix))
        {
            labels.push(next);
            let _ = cells.next();
        }
        if labels.len() > 1 {
            groups.push((
                start..start + labels.len(),
                HistoryCell::System {
                    content: template.replace("{label}", &labels.join(" → ")),
                },
            ));
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_permission_changes_share_one_localized_sentence() {
        for locale in [Locale::En, Locale::Ja] {
            let template = tr(locale, MessageId::PermissionsChangedReceipt);
            let receipt = |mode: &str| HistoryCell::System {
                content: template.replace("{label}", mode),
            };
            let history = [
                receipt("Plan"),
                receipt("Auto-Review"),
                receipt("Full Access"),
                receipt("Ask"),
                receipt("Accept Edits"),
                receipt("Plan"),
                receipt("Full Access"),
                HistoryCell::System {
                    content: "Connection lost".into(),
                },
                receipt("Ask"),
                HistoryCell::User {
                    content: template.replace("{label}", "Plan"),
                },
                receipt("Full Access"),
            ];
            let grouped = groups(&history, locale);
            let [(indices, HistoryCell::System { content })] = grouped.as_slice() else {
                panic!("only the consecutive system receipts should share a line");
            };
            assert_eq!(indices, &(0..7));
            assert_eq!(
                *content,
                template.replace(
                    "{label}",
                    "Plan → Auto-Review → Full Access → Ask → Accept Edits → Plan → Full Access"
                )
            );
        }
    }
}
