use codewhale_models::{ContentBlock, Message};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::session_manager::{
    DEFAULT_SESSION_TITLE, SessionMetadata, extract_user_prompt, sanitize_session_title,
};

pub const DERIVED_TITLE_MAX_WIDTH: usize = 44;
const MAX_WORDS: usize = 7;
const MIN_CLAUSE_WORDS: usize = 3;
const MIN_CJK_CLAUSE_WIDTH: usize = 8;
const MAX_INPUT_CHARS: usize = 8_000;
const MAX_SENTENCES: usize = 16;
const MAX_PROMPTS: usize = 8;
const LEGACY_TITLE_CHARS: [usize; 2] = [50, 60];

const LEADING_FILLER: &[&str] = &[
    "good morning",
    "good afternoon",
    "good evening",
    "hi there",
    "hi claude",
    "hi codewhale",
    "hi",
    "hello there",
    "hello claude",
    "hello codewhale",
    "hello",
    "hey there",
    "hey claude",
    "hey codewhale",
    "hey",
    "thanks",
    "thank you",
    "okay",
    "ok",
    "so",
    "now",
    "also",
    "just",
    "please",
    "pls",
    "plz",
    "kindly",
    "can you",
    "could you",
    "would you",
    "will you",
    "can we",
    "could we",
    "i want you to",
    "i want to",
    "i want",
    "i need you to",
    "i need to",
    "i need",
    "i'd like you to",
    "i'd like to",
    "i'd like",
    "i would like you to",
    "i would like to",
    "i would like",
    "we need to",
    "we want to",
    "we should",
    "you need to",
    "your task is to",
    "your job is to",
    "let's",
    "lets",
    "let us",
    "help me to",
    "help me",
    "go ahead and",
    "por favor",
    "hola",
    "puedes",
    "podrías",
    "ayúdame a",
    "necesito que",
    "quiero que",
    "olá",
    "oi",
    "você pode",
    "pode",
    "me ajude a",
    "preciso que",
    "bonjour",
    "salut",
    "peux-tu",
    "pouvez-vous",
    "s'il te plaît",
    "s'il vous plaît",
    "aide-moi à",
    "hallo",
    "bitte",
    "kannst du bitte",
    "kannst du",
    "können sie bitte",
    "können sie",
    "hilf mir",
    "xin chào",
    "vui lòng",
    "hãy",
    "giúp tôi",
    "halo",
    "tolong",
    "bisakah kamu",
    "bantu saya",
    "привет",
    "здравствуйте",
    "пожалуйста",
    "помоги мне",
    "привіт",
    "будь ласка",
    "допоможи мені",
    "si us plau",
    "नमस्ते",
    "कृपया",
];

const LEADING_CJK_FILLER: &[&str] = &[
    "你好",
    "您好",
    "請幫我",
    "请帮我",
    "麻煩你",
    "麻烦你",
    "麻煩",
    "麻烦",
    "能不能",
    "可不可以",
    "可以幫我",
    "可以帮我",
    "你能",
    "幫我",
    "帮我",
    "我想要",
    "我想",
    "我需要",
    "現在",
    "现在",
    "請",
    "请",
    "こんにちは",
    "お願いします",
    "すみません",
    "안녕하세요",
    "안녕",
];

const TRAILING_CJK_FILLER: &[&str] = &[
    "してください",
    "て下さい",
    "てください",
    "をお願いします",
    "お願いします",
    "해 주세요",
    "해주세요",
    "해 줘",
    "해줘",
    "주세요",
    "谢谢",
    "謝謝",
    "吗",
    "嗎",
    "吧",
];

const CHATTER: &[&str] = &[
    "a",
    "again",
    "ahead",
    "and",
    "are",
    "as",
    "at",
    "can",
    "check",
    "continue",
    "could",
    "do",
    "doing",
    "fix",
    "go",
    "going",
    "good",
    "great",
    "hello",
    "help",
    "here",
    "hey",
    "hi",
    "how",
    "i",
    "is",
    "it",
    "keep",
    "look",
    "me",
    "more",
    "my",
    "next",
    "no",
    "now",
    "ok",
    "okay",
    "on",
    "ping",
    "please",
    "proceed",
    "see",
    "something",
    "start",
    "sup",
    "test",
    "testing",
    "thank",
    "thanks",
    "that",
    "the",
    "there",
    "these",
    "this",
    "those",
    "to",
    "try",
    "up",
    "what",
    "what's",
    "with",
    "yes",
    "yo",
    "you",
    "your",
    "hola",
    "gracias",
    "bonjour",
    "merci",
    "hallo",
    "danke",
    "olá",
    "oi",
    "привет",
    "привіт",
    "你好",
    "您好",
    "继续",
    "繼續",
    "测试",
    "測試",
    "好的",
    "谢谢",
    "謝謝",
    "続けて",
    "続き",
    "テスト",
    "계속",
    "테스트",
];

const CLAUSE_WORDS: &[&str] = &[
    "after", "because", "before", "but", "if", "since", "that", "then", "when", "where", "which",
    "while", "who", "whose",
];

const LIGHT_WORDS: &[&str] = &[
    "a", "an", "and", "as", "at", "by", "for", "from", "in", "into", "my", "of", "on", "or", "our",
    "so", "the", "their", "this", "to", "via", "with", "con", "de", "del", "der", "des", "die",
    "das", "du", "el", "en", "et", "la", "le", "les", "los", "mit", "para", "pour", "und", "von",
    "y",
];

const SECRET_NOUNS: &[&str] = &[
    "key",
    "passphrase",
    "passwd",
    "password",
    "pin",
    "secret",
    "token",
];

fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{1100}'..='\u{11ff}'
        | '\u{3040}'..='\u{30ff}'
        | '\u{3130}'..='\u{318f}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7af}'
        | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3ffff}')
}

fn has_cjk(text: &str) -> bool {
    text.chars().any(is_cjk)
}

fn normalized(word: &str) -> String {
    word.trim_matches(|ch: char| !ch.is_alphanumeric())
        .replace('\u{2019}', "'")
        .to_lowercase()
}

pub fn derived_session_title(messages: &[impl AsRef<Message>]) -> Option<String> {
    let mut provisional = None;
    for prompt in user_prompts(messages).take(MAX_PROMPTS) {
        if let Some(title) = title_from_prompt(prompt) {
            return Some(title);
        }
        if provisional.is_none() {
            provisional = provisional_title(prompt);
        }
    }
    provisional
}

pub(crate) fn is_internal_runtime_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if codewhale_core::prefix_cache::is_context_update_envelope(trimmed) {
        return true;
    }
    if trimmed.starts_with("<codewhale:runtime_event ")
        && trimmed.ends_with("</codewhale:runtime_event>")
    {
        return true;
    }
    if trimmed.starts_with('{')
        && serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .is_some_and(|value| {
                value["type"] == "current_deferred_toolbox"
                    && value["active_deferred_tools"].is_array()
            })
    {
        return true;
    }
    let instruction_header = codewhale_localization::tr(
        codewhale_localization::Locale::En,
        codewhale_localization::MessageId::InstructionNoticeHeader,
    );
    trimmed.lines().next().is_some_and(|line| {
        line == instruction_header.as_ref()
            || line == "Standing instructions were trimmed or skipped before this session started:"
    })
}

fn user_prompts(messages: &[impl AsRef<Message>]) -> impl Iterator<Item = &str> {
    messages
        .iter()
        .map(AsRef::as_ref)
        .filter(|message| {
            codewhale_models::turn_classify::classify_user_turn_prompt(message)
                != codewhale_models::turn_classify::UserTurnPromptKind::NotPrompt
        })
        .filter_map(|message| {
            message.content.iter().find_map(|block| match block {
                ContentBlock::Text { text, .. } => Some(extract_user_prompt(text))
                    .filter(|prompt| !is_internal_runtime_text(prompt)),
                _ => None,
            })
        })
}

#[must_use]
pub fn is_provisional_title(title: &str) -> bool {
    let title = title.trim();
    title.eq_ignore_ascii_case(DEFAULT_SESSION_TITLE)
        || slash_command(title).is_some_and(|(_, rest)| rest.is_empty())
        || !is_informative(&title.split_whitespace().collect::<Vec<_>>())
}

#[must_use]
pub fn title_should_refine(stored: &str, derived: &str) -> bool {
    stored != derived
        && derived != DEFAULT_SESSION_TITLE
        && (stored == DEFAULT_SESSION_TITLE
            || is_provisional_title(stored) && !is_provisional_title(derived))
}

#[must_use]
pub fn title_from_prompt(prompt: &str) -> Option<String> {
    title_from_prepared(&prepared_text(prompt, false))
        .or_else(|| title_from_prepared(&prepared_text(prompt, true)))
}

fn title_from_prepared(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    if let Some((command, rest)) = slash_command(trimmed) {
        let first_line = rest.lines().next().unwrap_or_default().trim();
        return match first_line.split_whitespace().count() {
            0 => title_from_text(rest),
            1 => {
                let argument = clean_words(first_line).into_iter().next();
                argument.map(|argument| fit(&[command.to_string(), argument]))
            }
            _ => title_from_text(rest),
        };
    }
    title_from_text(trimmed)
}

#[must_use]
pub fn prompt_title(prompt: &str) -> Option<String> {
    title_from_prompt(prompt).or_else(|| provisional_title(prompt))
}

#[must_use]
pub fn shortened_legacy_title(stored: &str) -> Option<String> {
    let body = stored.strip_suffix("...")?;
    if !LEGACY_TITLE_CHARS.contains(&stored.chars().count()) {
        return None;
    }
    let whole = body
        .rsplit_once(char::is_whitespace)
        .map_or(body, |(whole, _)| whole);
    title_from_prompt(whole)
}

fn slash_command(text: &str) -> Option<(&str, &str)> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let (command, rest) = text.split_at(end);
    let name = command.strip_prefix('/')?;
    (name.starts_with(|ch: char| ch.is_ascii_alphabetic())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':')))
    .then_some((command, rest.trim()))
}

fn provisional_title(prompt: &str) -> Option<String> {
    let text = prepared_text(prompt, false);
    if let Some((command, _)) = slash_command(text.trim_start()) {
        return Some(command.to_string());
    }
    text.lines()
        .map(clean_words)
        .find(|words| !words.is_empty())
        .map(|words| capitalized(fit(&words)))
        .filter(|title| title.chars().any(char::is_alphanumeric))
}

fn prepared_text(prompt: &str, unwrap_pasted: bool) -> String {
    let bounded: String = prompt.chars().take(MAX_INPUT_CHARS).collect();
    let bounded = bounded
        .split("\n\n---\n\nLocal context from @mentions:")
        .next()
        .unwrap_or_default();
    let mut out = String::with_capacity(bounded.len());
    let mut fenced = false;
    let mut closing: Option<String> = None;
    let lines: Vec<&str> = bounded.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let start = line.trim_start();
        if let Some(tag) = &closing {
            if line.contains(tag.as_str()) {
                closing = None;
            }
            continue;
        }
        if start.starts_with("```") || start.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced || start.starts_with(['>', '|']) || start.starts_with("[Pasted") {
            continue;
        }
        if unwrap_pasted && (start.starts_with("</") || opening_tag(start).is_some()) {
            continue;
        }
        if let Some(tag) = opening_tag(start) {
            let end = format!("</{tag}>");
            if start.contains(&end) {
                continue;
            }
            if lines[index + 1..].iter().any(|line| line.contains(&end)) {
                closing = Some(end);
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    codewhale_sanitize::redact::redact_secrets(&out)
}

fn opening_tag(line: &str) -> Option<&str> {
    let body = line.strip_prefix('<')?;
    let end = body.find(|ch: char| ch.is_whitespace() || ch == '>')?;
    let name = &body[..end];
    (name.starts_with(|ch: char| ch.is_ascii_alphabetic())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.')))
    .then_some(name)
}

fn title_from_text(text: &str) -> Option<String> {
    let mut persona = None;
    for sentence in sentences(text).take(MAX_SENTENCES) {
        let spoken = clean_words(&sentence).len();
        let words = task_words(&sentence);
        let leftover = words.len() == 1 && spoken > 1 && !has_cjk(&words[0]);
        if leftover || !is_informative(&words) {
            continue;
        }
        let opening = words
            .iter()
            .take(2)
            .map(|word| normalized(word))
            .collect::<Vec<_>>()
            .join(" ");
        if matches!(opening.as_str(), "you are" | "you're a" | "act as") {
            persona.get_or_insert(words);
            continue;
        }
        return Some(finish(&words));
    }
    persona.map(|words| finish(&words))
}

fn sentences(text: &str) -> impl Iterator<Item = String> {
    text.lines().flat_map(|line| {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            let ends = matches!(ch, '。' | '！' | '？')
                || matches!(ch, '.' | '!' | '?')
                    && chars.peek().is_none_or(|next| next.is_whitespace());
            if ends {
                out.push(std::mem::take(&mut current));
            } else {
                current.push(ch);
            }
        }
        out.push(current);
        out.retain(|sentence| sentence.chars().any(char::is_alphanumeric));
        out
    })
}

fn clean_words(sentence: &str) -> Vec<String> {
    let sentence = sanitize_session_title(sentence);
    let mut words: Vec<String> = Vec::new();
    let mut secret_next = false;
    let mut tokens = sentence.split_whitespace().peekable();
    while let Some(raw) = tokens.next() {
        let word = raw.trim_matches(|ch| matches!(ch, '`' | '*'));
        if words.is_empty()
            && (word.chars().all(|ch| !ch.is_alphanumeric()) || is_list_number(word))
        {
            continue;
        }
        let plain = normalized(word);
        if secret_next {
            if matches!(plain.as_str(), "is" | "") {
                continue;
            }
            secret_next = false;
            continue;
        }
        if !word.contains("://") && looks_secret(word) {
            continue;
        }
        let names_secret = SECRET_NOUNS.contains(&plain.as_str());
        secret_next = names_secret
            && (word.ends_with([':', '='])
                || tokens
                    .peek()
                    .is_some_and(|next| next.eq_ignore_ascii_case("is")));
        words.push(readable_reference(word));
    }
    words
}

fn is_list_number(word: &str) -> bool {
    word.strip_suffix(['.', ')'])
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit()))
}

fn looks_secret(word: &str) -> bool {
    if word.contains(codewhale_sanitize::redact::REDACTED)
        || codewhale_sanitize::redact::contains_bare_secret_token(word)
    {
        return true;
    }
    let core = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric());
    if core
        .split_once('@')
        .is_some_and(|(user, host)| !user.is_empty() && host.contains('.') && !host.contains('/'))
    {
        return true;
    }
    let opaque = core
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '+' | '='));
    if !opaque {
        return false;
    }
    let digits = core.chars().filter(char::is_ascii_digit).count();
    let letters = core.chars().filter(char::is_ascii_alphabetic).count();
    let compact: String = core.chars().filter(|ch| *ch != '-').collect();
    if compact.len() >= 12 && digits > 0 && compact.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return true;
    }
    let mixed_case = core.chars().any(|ch| ch.is_ascii_uppercase())
        && core.chars().any(|ch| ch.is_ascii_lowercase());
    digits >= 2
        && letters >= 2
        && (core.len() >= 16 && mixed_case || core.len() >= 20 && !core.contains(['-', '_']))
}

fn readable_reference(word: &str) -> String {
    let bare = word.strip_prefix('@').unwrap_or(word);
    let core = bare.trim_matches(|ch| matches!(ch, '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';'));
    let core = core.trim_end_matches(['.', ':']);
    if let Some((_, rest)) = core
        .split_once("://")
        .filter(|(scheme, _)| scheme.chars().all(|ch| ch.is_ascii_alphanumeric()))
    {
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
        let host = parts.first().copied().unwrap_or_default();
        let host = host.rsplit('@').next().unwrap_or(host);
        return match parts.as_slice() {
            [_, _, repo, "issues" | "pull" | "merge_requests", number, ..]
                if number.chars().all(|ch| ch.is_ascii_digit()) =>
            {
                format!("{repo}#{number}")
            }
            _ => host.to_string(),
        };
    }
    let separators = core.matches(['/', '\\']).count();
    let leaf = core
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or_default();
    let rooted = core.starts_with("~/") || core.starts_with("./") || core.starts_with("../");
    if rooted || separators >= 2 || separators == 1 && leaf.contains('.') {
        let leaf = leaf.split(':').next().unwrap_or(leaf);
        if leaf.chars().any(char::is_alphanumeric) {
            return leaf.to_string();
        }
    }
    bare.to_string()
}

fn task_words(sentence: &str) -> Vec<String> {
    let mut words = clean_words(sentence);
    loop {
        let filler = LEADING_FILLER
            .iter()
            .map(|phrase| phrase.split(' '))
            .find_map(|phrase| {
                let count = phrase.clone().count();
                (count <= words.len()
                    && phrase
                        .zip(&words)
                        .all(|(expected, word)| normalized(word) == expected))
                .then_some(count)
            });
        if let Some(count) = filler {
            words.drain(..count);
            continue;
        }
        let Some(first) = words.first_mut() else {
            break;
        };
        let Some(rest) = LEADING_CJK_FILLER
            .iter()
            .find_map(|filler| first.strip_prefix(filler))
        else {
            break;
        };
        let rest = rest
            .trim_start_matches(|ch: char| !ch.is_alphanumeric())
            .to_string();
        if rest.is_empty() {
            words.remove(0);
        } else {
            *first = rest;
        }
    }
    let mut joined = words.join(" ");
    while let Some(rest) = TRAILING_CJK_FILLER
        .iter()
        .find_map(|filler| joined.strip_suffix(filler))
        .filter(|rest| rest.width() >= 4)
    {
        joined = rest.trim_end().to_string();
    }
    joined.split_whitespace().map(str::to_string).collect()
}

fn is_informative(words: &[impl AsRef<str>]) -> bool {
    let mut meaning = words
        .iter()
        .map(|word| normalized(word.as_ref()))
        .filter(|word| !word.is_empty() && !CHATTER.contains(&word.as_str()))
        .peekable();
    if meaning.peek().is_none() {
        return false;
    }
    words.len() > 1
        || meaning
            .next()
            .is_some_and(|word| has_cjk(&word) && word.width() >= 4 || word.chars().count() >= 4)
}

fn finish(words: &[String]) -> String {
    let words = first_clause(words);
    let over = |words: &[String]| {
        words.len() > MAX_WORDS || words.join(" ").width() > DERIVED_TITLE_MAX_WIDTH
    };
    let words = if over(&words) {
        words
            .into_iter()
            .enumerate()
            .filter(|(index, word)| *index == 0 || normalized(word) != "the")
            .map(|(_, word)| word)
            .collect()
    } else {
        words
    };
    capitalized(fit(&words))
}

fn first_clause(words: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut weight = 0;
    for word in words {
        let plain = normalized(word);
        if weight >= MIN_CLAUSE_WORDS && CLAUSE_WORDS.contains(&plain.as_str()) {
            break;
        }
        if has_cjk(word)
            && let Some(cut) = word.char_indices().find_map(|(at, ch)| {
                (matches!(ch, '，' | '；' | '：' | ',')
                    && kept.join(" ").width() + word[..at].width() >= MIN_CJK_CLAUSE_WIDTH)
                    .then_some(at)
            })
        {
            kept.push(word[..cut].to_string());
            break;
        }
        weight += usize::from(!plain.is_empty() && !LIGHT_WORDS.contains(&plain.as_str()));
        kept.push(word.clone());
        if weight >= MIN_CLAUSE_WORDS
            && (word.ends_with([',', ';', ':']) || matches!(word.as_str(), "-" | "–" | "—"))
        {
            break;
        }
    }
    kept
}

fn fit(words: &[String]) -> String {
    let mut out = String::new();
    let mut cut = false;
    for (index, word) in words.iter().enumerate() {
        if index == MAX_WORDS {
            cut = true;
            break;
        }
        let gap = usize::from(!out.is_empty());
        if out.width() + gap + word.width() <= DERIVED_TITLE_MAX_WIDTH {
            if gap == 1 {
                out.push(' ');
            }
            out.push_str(word);
            continue;
        }
        cut = true;
        let room = DERIVED_TITLE_MAX_WIDTH.saturating_sub(out.width() + gap + 1);
        if out.is_empty() || has_cjk(word) && room >= MIN_CJK_CLAUSE_WIDTH {
            if gap == 1 {
                out.push(' ');
            }
            out.push_str(&leading_graphemes(word, room));
            out.push('…');
            return out;
        }
        break;
    }
    if cut {
        while let Some((head, tail)) = out.rsplit_once(' ') {
            if !LIGHT_WORDS.contains(&normalized(tail).as_str()) {
                break;
            }
            out.truncate(head.len());
        }
    }
    out.trim_end_matches([
        ',', ';', ':', '.', '，', '；', '：', '、', '-', '–', '—', ' ',
    ])
    .to_string()
}

fn leading_graphemes(text: &str, max_width: usize) -> String {
    let mut out = String::new();
    let mut width = 0;
    for grapheme in text.graphemes(true) {
        width += grapheme.width();
        if width > max_width {
            break;
        }
        out.push_str(grapheme);
    }
    out
}

fn capitalized(title: String) -> String {
    let first = title.split(' ').next().unwrap_or_default();
    let ordinary = first.chars().all(char::is_lowercase)
        && first.chars().count() > 1
        && (!first.is_ascii() || first.contains(['a', 'e', 'i', 'o', 'u']))
        && first.chars().all(|ch| ch.width().is_some());
    let mut chars = title.chars();
    match chars.next() {
        Some(ch) if ordinary => ch.to_uppercase().chain(chars).collect(),
        _ => title,
    }
}

impl SessionMetadata {
    #[must_use]
    pub fn with_display_title(mut self) -> Self {
        if !self.title_is_custom
            && let Some(title) = shortened_legacy_title(&self.title)
        {
            self.title = title;
        }
        self
    }
}

#[cfg(test)]
#[path = "session_title/tests.rs"]
mod tests;
