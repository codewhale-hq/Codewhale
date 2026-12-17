use std::io::{self, Write};

fn selections(line: &str, count: usize) -> Option<Vec<usize>> {
    if line.len() > 256 || !line.is_ascii() {
        return None;
    }
    let trimmed = line.trim_matches(' ');
    if trimmed.is_empty() {
        return Some(Vec::new());
    }
    let mut picked: Vec<usize> = Vec::new();
    for part in trimmed.split(',') {
        let part = part.trim_matches(' ');
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let number: usize = part.parse().ok()?;
        if number == 0 || number > count {
            return None;
        }
        let index = number - 1;
        if picked.contains(&index) {
            return None;
        }
        picked.push(index);
    }
    Some(picked)
}

fn read_bounded_line(reader: &mut impl io::BufRead) -> io::Result<String> {
    let mut buf = Vec::new();
    io::BufRead::read_until(&mut io::Read::take(&mut *reader, 256), b'\n', &mut buf)?;
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "input line rejected");
    if buf.pop() != Some(b'\n') {
        return Err(bad());
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    let line = String::from_utf8(buf).map_err(|_| bad())?;
    if line.chars().any(char::is_control) {
        return Err(bad());
    }
    Ok(line)
}

pub(super) enum Manage {
    Continue,
    Skip,
    Remove(usize),
}

pub(super) fn manage(
    reader: &mut impl io::BufRead,
    out: &mut impl Write,
    account: &str,
    entries: &[String],
    can_add: bool,
) -> io::Result<Manage> {
    writeln!(out, "Cloud keys saved to account {account}")?;
    for (i, label) in entries.iter().enumerate() {
        writeln!(out, "{}. {label}", i + 1)?;
    }
    if can_add {
        write!(
            out,
            "Type add to save other keys, remove to disconnect one, or Enter to skip > "
        )?;
    } else {
        write!(
            out,
            "Type remove to disconnect one key or press Enter to skip > "
        )?;
    }
    out.flush()?;
    match read_bounded_line(reader)?.as_str() {
        "add" if can_add => return Ok(Manage::Continue),
        "remove" => {}
        _ => return Ok(Manage::Skip),
    }
    write!(out, "Key number to remove > ")?;
    out.flush()?;
    let Some(picked) = selections(&read_bounded_line(reader)?, entries.len()) else {
        return Ok(Manage::Skip);
    };
    let [index] = picked.as_slice() else {
        return Ok(Manage::Skip);
    };
    writeln!(out, "Remove {} from account {account}?", entries[*index])?;
    writeln!(
        out,
        "Clear the key in each running session separately. Your local key stays on this device."
    )?;
    write!(out, "Type remove to confirm or press Enter to cancel > ")?;
    out.flush()?;
    if read_bounded_line(reader)? == "remove" {
        return Ok(Manage::Remove(*index));
    }
    Ok(Manage::Skip)
}

pub(super) fn choose(
    reader: &mut impl io::BufRead,
    out: &mut impl Write,
    account: &str,
    labels: &[&str],
) -> io::Result<Vec<usize>> {
    if labels.is_empty() {
        return Ok(Vec::new());
    }
    writeln!(out, "Optional cloud model access for account {account}")?;
    writeln!(
        out,
        "Codewhale encrypts saved keys in your account and loads them into cloud sessions when needed."
    )?;
    writeln!(
        out,
        "Browser sign-ins and environment variables stay on this device."
    )?;
    for (i, label) in labels.iter().enumerate() {
        writeln!(out, "{}. {label}", i + 1)?;
    }
    write!(
        out,
        "Choose numbers separated by commas, or press Enter to skip > "
    )?;
    out.flush()?;
    let line = read_bounded_line(reader)?;
    if line.trim().is_empty() {
        return Ok(Vec::new());
    }
    let picked = selections(&line, labels.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "selection rejected"))?;
    writeln!(out, "Destination account {account}")?;
    for &i in &picked {
        writeln!(out, "  {}", labels[i])?;
    }
    write!(
        out,
        "Type save to store these keys or press Enter to cancel > "
    )?;
    out.flush()?;
    if read_bounded_line(reader)? != "save" {
        return Ok(Vec::new());
    }
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(input: &str) -> io::Result<Vec<usize>> {
        choose(
            &mut input.as_bytes(),
            &mut Vec::new(),
            "acct-one",
            &["A", "B", "C"],
        )
    }

    #[test]
    fn accepts_only_explicit_numbers_and_confirmation() {
        assert_eq!(prompt("3, 1\r\nsave\r\n").unwrap(), vec![2, 0]);
        for input in ["\n", "1\n\n", "1\nSAVE\n", "1\nsave \n"] {
            assert!(prompt(input).unwrap().is_empty());
        }
    }

    #[test]
    fn rejects_incomplete_oversized_and_invalid_input() {
        for line in [
            "0",
            "4",
            "1,1",
            "-1",
            "1,",
            "1.0",
            "1\t",
            "all",
            "1\u{1b}",
            "18446744073709551616",
        ] {
            assert!(prompt(&format!("{line}\nsave\n")).is_err());
        }
        assert!(prompt(&format!("1{}\nsave\n", " ".repeat(255))).is_err());
        assert!(prompt("1\nsave").is_err());
        assert!(prompt("").is_err());
    }
}
