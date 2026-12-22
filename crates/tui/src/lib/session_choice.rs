use anyhow::{Result, anyhow, bail};

pub(super) fn chosen_index(input: &str, session_count: usize) -> Result<usize> {
    let input = input.trim();
    if input.is_empty() {
        bail!("No session selected.");
    }
    let number: usize = input.parse().map_err(|_| anyhow!("Invalid input"))?;
    number
        .checked_sub(1)
        .filter(|index| *index < session_count)
        .ok_or_else(|| anyhow!("Selection out of range"))
}

#[cfg(test)]
mod tests {
    use super::chosen_index;

    #[test]
    fn session_choice_accepts_only_the_numbers_shown() {
        assert_eq!(chosen_index("1\n", 3).unwrap(), 0);
        assert_eq!(chosen_index(" 3 ", 3).unwrap(), 2);
        for (input, message) in [
            ("0", "Selection out of range"),
            ("4", "Selection out of range"),
            ("-1", "Invalid input"),
            ("first", "Invalid input"),
            ("\n", "No session selected."),
        ] {
            assert_eq!(
                chosen_index(input, 3).unwrap_err().to_string(),
                message,
                "{input:?}"
            );
        }
    }
}
