use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use codewhale_engine::tools::subagent::FleetBoardPost;
use codewhale_runtime::artifacts::open_session_relative;
use tokio::sync::oneshot;

const FILE: &str = "fleet-board.jsonl";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
pub(crate) const PAGE_SIZE: usize = 50;

#[derive(Debug, Default)]
pub(crate) struct SavedPage {
    pub posts: Vec<FleetBoardPost>,
    pub earlier: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PostId {
    pub seq: u64,
    at: u64,
}

impl PostId {
    pub(crate) fn of(post: &FleetBoardPost) -> Self {
        Self {
            seq: post.seq,
            at: post.created_at_ms,
        }
    }
}

impl std::fmt::Display for PostId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.seq.fmt(f)
    }
}

enum Job {
    Flush(oneshot::Sender<()>),
    Append(String, FleetBoardPost),
    Read(
        String,
        Option<PostId>,
        oneshot::Sender<io::Result<SavedPage>>,
    ),
}

fn journal(session: &str, create: bool) -> io::Result<codewhale_util::files::WorkspaceFile> {
    open_session_relative(session, Path::new(FILE), create)
}

fn append(session: &str, post: &FleetBoardPost, limit: u64) -> io::Result<()> {
    let file = journal(session, true)?;
    let mut line = serde_json::to_vec(post)?;
    line.push(b'\n');
    let length = line.len() as u64;
    if length > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "board post exceeds journal size",
        ));
    }
    let mut writer = file.open_update(true, true)?;
    let size = writer.metadata()?.len();
    let mut last = [b'\n'];
    if size > 0 && size <= limit - length {
        writer.seek(SeekFrom::End(-1))?;
        writer.read_exact(&mut last)?;
    }
    if size <= limit - length && (last == [b'\n'] || size < limit - length) {
        if last != [b'\n'] {
            line.insert(0, b'\n');
        }
        return writer.write_all(&line);
    }
    drop(writer);
    let text = read_all(&file.open_file()?)?;
    let end = text
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    let text = &text[..end];
    let start = (text.len() / 2).max(text.len().saturating_sub((limit - length) as usize));
    let start = text[start..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(text.len(), |at| start + at + 1);
    let mut kept = text[start..].to_vec();
    kept.extend_from_slice(&line);
    file.replace(&kept)
}

fn read_all(mut file: &std::fs::File) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    let size = file.metadata()?.len();
    if size > MAX_BYTES {
        file.seek(SeekFrom::Start(size - MAX_BYTES))?;
    }
    file.take(MAX_BYTES).read_to_end(&mut text)?;
    Ok(text)
}

fn read(session: &str, before: Option<PostId>) -> io::Result<SavedPage> {
    let missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let file = match journal(session, false).and_then(|file| file.open_file()) {
        Ok(file) => file,
        Err(error) if missing(&error) => return Ok(SavedPage::default()),
        Err(error) => return Err(error),
    };
    let mut posts: Vec<FleetBoardPost> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in read_all(&file)?.split(|byte| *byte == b'\n') {
        if let Ok(post) = serde_json::from_slice::<FleetBoardPost>(line)
            && seen.insert(PostId::of(&post))
        {
            posts.push(post);
        }
    }
    let end = before.map_or(posts.len(), |id| {
        posts
            .iter()
            .position(|post| PostId::of(post) == id)
            .unwrap_or_else(|| posts.partition_point(|post| post.created_at_ms < id.at))
    });
    let start = end.saturating_sub(PAGE_SIZE);
    posts.truncate(end);
    Ok(SavedPage {
        posts: posts.split_off(start),
        earlier: start > 0,
    })
}

static WORKER: OnceLock<Sender<Job>> = OnceLock::new();

pub(crate) async fn flush() {
    if let Some(worker) = WORKER.get() {
        let (tx, rx) = oneshot::channel();
        if worker.send(Job::Flush(tx)).is_err() || rx.await.is_err() {
            tracing::warn!("Fleet journal stopped before shutdown");
        }
    }
}

fn worker() -> &'static Sender<Job> {
    WORKER.get_or_init(|| {
        let (send, jobs) = channel();
        let spawned = std::thread::Builder::new()
            .name("fleet-board-journal".into())
            .spawn(move || {
                for job in jobs {
                    match job {
                        Job::Flush(done) => {
                            let _ = done.send(());
                        }
                        Job::Append(session, post) => {
                            if let Err(error) = append(&session, &post, MAX_BYTES) {
                                tracing::warn!(%error, "could not save a Fleet board post");
                            }
                        }
                        Job::Read(session, before, reply) => {
                            let _ = reply.send(read(&session, before));
                        }
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "could not start the Fleet board journal");
        }
        send
    })
}

pub(crate) fn save(session: &str, post: &FleetBoardPost) {
    let _ = worker().send(Job::Append(session.to_owned(), post.clone()));
}

pub(crate) fn load(
    session: &str,
    before: Option<PostId>,
) -> oneshot::Receiver<io::Result<SavedPage>> {
    let (reply, result) = oneshot::channel();
    let _ = worker().send(Job::Read(session.to_owned(), before, reply));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::tools::subagent::FleetBoardPostKind;

    fn post(seq: u64, at: u64, body: &str) -> FleetBoardPost {
        FleetBoardPost {
            seq,
            author: "worker".into(),
            mentions: Vec::new(),
            channel: None,
            body: body.into(),
            kind: FleetBoardPostKind::Message,
            created_at_ms: at,
        }
    }

    #[test]
    fn saved_board_pages_reach_the_first_post_across_an_engine_restart() {
        let session = format!("board-{}", uuid::Uuid::new_v4());
        assert!(read(&session, None).unwrap().posts.is_empty());
        for seq in 1..=70 {
            append(&session, &post(seq, seq, "first run"), MAX_BYTES).unwrap();
        }
        append(&session, &post(70, 70, "first run"), MAX_BYTES).unwrap();
        for seq in 1..=40 {
            append(&session, &post(seq, 1_000 + seq, "second run"), MAX_BYTES).unwrap();
        }
        let mut before = None;
        let mut all = Vec::new();
        loop {
            let page = read(&session, before).unwrap();
            assert!(page.posts.len() <= PAGE_SIZE);
            before = page.posts.first().map(PostId::of);
            all.splice(0..0, page.posts);
            if !page.earlier {
                break;
            }
        }
        let expected = (1..=70).chain((1..=40).map(|seq| 1_000 + seq));
        assert!(all.iter().map(|post| post.created_at_ms).eq(expected));
    }

    #[tokio::test]
    async fn a_torn_tail_cannot_swallow_the_next_post_and_flush_drains_the_queue() {
        let session = format!("board-torn-{}", uuid::Uuid::new_v4());
        append(&session, &post(1, 1, "saved"), MAX_BYTES).unwrap();
        journal(&session, false)
            .unwrap()
            .open_update(false, true)
            .unwrap()
            .write_all(br#"{"seq":2,"body":"interrupted"#)
            .unwrap();
        save(&session, &post(3, 3, "recovered"));
        flush().await;
        let page = read(&session, None).unwrap();
        assert!(page.posts.iter().map(|post| post.seq).eq([1, 3]));
    }

    #[test]
    fn a_full_journal_lets_go_of_the_oldest_half_and_keeps_whole_posts() {
        let session = format!("board-{}", uuid::Uuid::new_v4());
        for seq in 1..=200 {
            append(&session, &post(seq, seq, &"x".repeat(100)), 8_192).unwrap();
        }
        let size = journal(&session, false)
            .and_then(|file| file.open_file())
            .and_then(|file| file.metadata())
            .unwrap()
            .len();
        assert!(size <= 8_192, "{size}");
        let page = read(&session, None).unwrap();
        assert_eq!(page.posts.last().unwrap().seq, 200);
        let seqs: Vec<_> = page.posts.iter().map(|post| post.seq).collect();
        assert!(seqs.windows(2).all(|pair| pair[1] == pair[0] + 1));
    }
}
