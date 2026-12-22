/// Values that may be attached to one option word, in every reading: the part
/// after `=`, and each tail of a short-option cluster (`-vtDIR`).
pub(super) fn attached_option_values(word: &str) -> impl Iterator<Item = &str> {
    let inline = word.split_once('=').map(|(_, value)| value);
    let cluster = word
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
        .unwrap_or_default();
    let tails = cluster
        .char_indices()
        .skip(1)
        .take(16)
        .map(|(at, _)| &cluster[at..]);
    inline
        .into_iter()
        .chain(tails)
        .filter(|value| !value.is_empty())
}

/// The target directory named by the option word at `index` and how many words
/// it spans, as `cp`, `mv`, `ln` and `install` read it: clustered, attached,
/// separate, or a shortened long option.
pub(super) fn target_directory<'a>(
    cmd: &str,
    args: &'a [String],
    index: usize,
) -> Option<(&'a str, usize)> {
    let word = args.get(index)?.as_str();
    let next = || args.get(index + 1).map(|value| (value.as_str(), 2));
    if word.starts_with("--") {
        let (name, inline) = match word.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (word, None),
        };
        if name.len() < 3 || !"--target-directory".starts_with(name) {
            return None;
        }
        return inline.map(|value| (value, 1)).or_else(next);
    }
    let cluster = word.strip_prefix('-')?;
    let takes_value: &[char] = if cmd == "install" {
        &['t', 'g', 'm', 'o', 'S', 'f', 'B']
    } else {
        &['t', 'S']
    };
    let at = cluster.find(takes_value)?;
    let attached = cluster[at..].strip_prefix('t')?;
    if attached.is_empty() {
        next()
    } else {
        Some((attached, 1))
    }
}

/// Where each source of a `cp`, `mv`, `ln` or `install` lands when the
/// destination is a directory: the destination joined with the source's name.
pub(super) fn copied_entries(cmd: &str, args: &[String]) -> Vec<String> {
    let mut target = None;
    let mut operands = Vec::new();
    let mut options = true;
    let mut index = 0;
    while let Some(word) = args.get(index) {
        if options && word == "--" {
            options = false;
        } else if options && let Some((dir, width)) = target_directory(cmd, args, index) {
            target = Some(dir);
            index += width;
            continue;
        } else if !options || !word.starts_with('-') || word == "-" {
            operands.push(word.as_str());
        }
        index += 1;
    }
    let Some(directory) = target.or_else(|| (operands.len() > 1).then(|| operands.pop()).flatten())
    else {
        return Vec::new();
    };
    let directory = directory.trim_end_matches(['/', '\\']);
    operands
        .into_iter()
        .filter_map(|source| {
            source
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .filter(|name| !name.is_empty() && !matches!(*name, "." | ".."))
        })
        .map(|name| format!("{directory}/{name}"))
        .collect()
}
