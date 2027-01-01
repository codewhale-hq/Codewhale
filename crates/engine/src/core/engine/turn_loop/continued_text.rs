use crate::llm_client::StreamEventBox;
use codewhale_models::{ContentBlockStart, Delta, StreamEvent};
use futures_util::StreamExt;

pub(super) fn skip_repeated_prefix(mut stream: StreamEventBox, previous: String) -> StreamEventBox {
    if previous.trim().is_empty() {
        return stream;
    }
    Box::pin(async_stream::stream! {
        let mut matched = 0;
        let mut block = None;
        let mut checking = true;
        while let Some(mut event) = stream.next().await {
            if checking {
                match &mut event {
                    Ok(StreamEvent::ContentBlockStart {
                        index,
                        content_block: ContentBlockStart::Text { text },
                    } | StreamEvent::ContentBlockDelta {
                        index,
                        delta: Delta::TextDelta { text },
                    }) if block.is_none_or(|i| i == *index) => {
                        block = Some(*index);
                        let rest = &previous[matched..];
                        if text.starts_with(rest) {
                            text.drain(..rest.len());
                            checking = false;
                            matched = 0;
                        } else if rest.starts_with(text.as_str()) {
                            matched += text.len();
                            text.clear();
                        } else {
                            text.insert_str(0, &previous[..matched]);
                            checking = false;
                            matched = 0;
                        }
                    }
                    Ok(StreamEvent::Ping) => {}
                    _ if block.is_some() => {
                        if let Some(index) = block && matched != 0 {
                            yield Ok(prefix_delta(index, &previous[..matched]));
                        }
                        checking = false;
                        matched = 0;
                    }
                    _ => {}
                }
            }
            yield event;
        }
        if let Some(index) = block && matched != 0 {
            yield Ok(prefix_delta(index, &previous[..matched]));
        }
    })
}

fn prefix_delta(index: u32, text: &str) -> StreamEvent {
    StreamEvent::ContentBlockDelta {
        index,
        delta: Delta::TextDelta {
            text: text.to_owned(),
        },
    }
}
