use super::*;

fn read_aloud_chunks(text: &str, limit: usize) -> impl Iterator<Item = &str> {
    let mut remaining = text.trim();
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let mut billed = 0;
        let end = remaining.char_indices().find_map(|(index, ch)| {
            billed += codewhale_engine::deepseek_media::deepseek_tts_billed_characters(
                ch.encode_utf8(&mut [0; 4]),
            );
            (billed > limit).then_some(index)
        });
        let (chunk, rest) = if let Some(end) = end {
            let prefix = &remaining[..end];
            let split = prefix
                .rfind("\n\n")
                .or_else(|| prefix.rfind(['.', '!', '?']).map(|index| index + 1))
                .or_else(|| prefix.rfind(char::is_whitespace))
                .filter(|&index| index > 0)
                .unwrap_or(end);
            remaining.split_at(split)
        } else {
            (remaining, "")
        };
        remaining = rest.trim_start();
        Some(chunk.trim_end())
    })
}

pub(super) fn start_read_aloud(app: &mut App, config: &Config, text: String) {
    if app.read_aloud_task.is_some() {
        return;
    }
    let config = config.clone();
    app.read_aloud_task = Some(tokio::spawn(async move {
        for chunk in read_aloud_chunks(
            &text,
            codewhale_engine::deepseek_media::DEEPSEEK_TTS_MAX_CHARS,
        ) {
            let speech =
                codewhale_engine::voice::synthesize_voice_tts(&config, chunk, None, Some("wav"))
                    .await?;
            codewhale_engine::voice::play_voice_wav(&speech.audio_bytes).await?;
        }
        Ok(())
    }));
}

pub(super) async fn poll_read_aloud(app: &mut App) {
    if app
        .read_aloud_task
        .as_ref()
        .is_some_and(tokio::task::JoinHandle::is_finished)
        && let Some(task) = app.read_aloud_task.take()
    {
        let error = match task.await {
            Ok(Ok(())) => return,
            Ok(Err(error)) => error.to_string(),
            Err(error) => error.to_string(),
        };
        let label = app.tr(MessageId::CtxMenuReadMessageFailed);
        app.push_status_toast(
            format!("{label}: {error}"),
            StatusToastLevel::Error,
            Some(8_000),
        );
        app.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::read_aloud_chunks;

    #[test]
    fn read_aloud_chunks_respect_paragraphs_and_unicode_limits() {
        let chunks: Vec<_> = read_aloud_chunks("First.\n\nSecond sentence.", 10).collect();
        assert_eq!(chunks, ["First.", "Second", "sentence."]);
        let chunks: Vec<_> = read_aloud_chunks("鯨鯨鯨鯨鯨", 4).collect();
        assert_eq!(chunks, ["鯨鯨", "鯨鯨", "鯨"]);
    }
}
