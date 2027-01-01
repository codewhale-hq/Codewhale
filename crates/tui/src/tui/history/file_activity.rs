use codewhale_localization::{Locale, MessageId, tr};

use super::{FileActivityKind, FileActivitySummary, tool_run};

impl FileActivitySummary {
    pub fn is_empty(&self) -> bool {
        self.files_read == 0
            && self.dirs_listed == 0
            && self.patterns_searched == 0
            && self.files_written == 0
    }

    pub fn compact_display(&self, locale: Locale) -> Vec<String> {
        let mut parts = Vec::new();
        for (count, clause, singular, plural) in [
            (
                self.files_read,
                MessageId::ActivityRead,
                MessageId::ActivityFileOne,
                MessageId::ActivityFileMany,
            ),
            (
                self.dirs_listed,
                MessageId::ActivityListed,
                MessageId::ActivityDirectoryOne,
                MessageId::ActivityDirectoryMany,
            ),
            (
                self.patterns_searched,
                MessageId::ActivitySearched,
                MessageId::ActivityPatternOne,
                MessageId::ActivityPatternMany,
            ),
            (
                self.files_written,
                MessageId::ActivityWrote,
                MessageId::ActivityFileOne,
                MessageId::ActivityFileMany,
            ),
        ] {
            if count > 0 {
                let count = tool_run::counted(count as usize, locale, singular, plural);
                parts.push(tr(locale, clause).replace("{items}", &count));
            }
        }
        parts
    }

    pub fn from_tool_name(name: &str) -> Option<FileActivityKind> {
        match name {
            "read_file" | "Read" | "read" => Some(FileActivityKind::Read),
            "list_dir" | "list_directory" | "Glob" | "glob" => Some(FileActivityKind::List),
            "search" | "grep" | "Grep" | "grep_files" | "file_search" | "codebase_search" => {
                Some(FileActivityKind::Search)
            }
            "write_file" | "Write" | "apply_patch" | "Edit" | "edit_file" | "fim_edit" => {
                Some(FileActivityKind::Write)
            }
            _ => None,
        }
    }
}

impl FileActivitySummary {
    pub fn record(&mut self, kind: FileActivityKind) {
        match kind {
            FileActivityKind::Read => self.files_read += 1,
            FileActivityKind::List => self.dirs_listed += 1,
            FileActivityKind::Search => self.patterns_searched += 1,
            FileActivityKind::Write => self.files_written += 1,
        }
    }
}
