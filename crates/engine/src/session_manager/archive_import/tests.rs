use super::*;
use crate::session_export::{SessionArchiveOptions, write_session_archive};
use codewhale_models::{ContentBlock, ImageUrlContent, Message, Role};
use codewhale_runtime::artifacts::{ArtifactKind, ArtifactRecord};
use std::io::{Read as _, Write as _};
use tar::EntryType;

type Member = (String, EntryType, Vec<u8>);
type Case = (&'static str, Box<dyn Fn(&mut Vec<Member>)>);

fn case(reason: &'static str, tamper: impl Fn(&mut Vec<Member>) + 'static) -> Case {
    (reason, Box::new(tamper))
}

struct Fixture {
    _root: tempfile::TempDir,
    source: SessionManager,
    target: SessionManager,
    archive: PathBuf,
    id: String,
}

fn text(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn history() -> Vec<Message> {
    vec![
        Message {
            role: Role::User,
            content: vec![
                ContentBlock::Text {
                    text: "Проверь снимок 📸 これは何".to_string(),
                    cache_control: None,
                },
                ContentBlock::ImageUrl {
                    image_url: ImageUrlContent {
                        url: "data:image/png;base64,iVBORw0KGgo=".to_string(),
                    },
                },
            ],
        },
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::thinking("look first"),
                ContentBlock::ToolUse {
                    execution_id: None,
                    id: "call_1".to_string(),
                    name: "bash".to_string(),
                    input: serde_json::json!({ "command": "ls" }),
                    caller: None,
                    thought_signature: None,
                },
            ],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                execution: None,
                execution_id: None,
                tool_use_id: "call_1".to_string(),
                content: "строка\n".repeat(2_000),
                is_error: None,
                content_blocks: None,
            }],
        },
        text(Role::Assistant, "done"),
    ]
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let source = SessionManager::new(root.path().join("a/sessions")).unwrap();
    let target = SessionManager::new(root.path().join("b/sessions")).unwrap();
    let mut session = create_saved_session(&history(), "test-model", root.path(), 64, None);
    let id = session.metadata.id.clone();
    session.metadata.parent_session_id = Some("parent-1".to_string());
    session.metadata.forked_from_message_count = Some(2);
    session.artifacts.push(ArtifactRecord {
        id: "art_call_1".to_string(),
        kind: ArtifactKind::ToolOutput,
        session_id: id.clone(),
        tool_call_id: "call_1".to_string(),
        tool_name: "bash".to_string(),
        created_at: Utc::now(),
        byte_size: 14,
        preview: "large".to_string(),
        storage_path: PathBuf::from("artifacts/art_call_1.txt"),
    });
    let dir = source.sessions_dir.join(&id);
    for (name, body) in [
        ("artifacts/art_call_1.txt", "large output".to_string()),
        (
            "artifacts/art_call_1.evidence.json",
            serde_json::json!({ "origin_session": id, "digest": "x" }).to_string(),
        ),
        ("mcp-media/clip.wav", "RIFF".to_string()),
    ] {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    source.save_session(&session).unwrap();
    let journal = session.journal.clone().unwrap_or_else(|| {
        SessionJournal::from_messages(session.messages.clone(), session.metadata.spawn_depth)
    });
    let mut off_branch = journal.entries[0].clone();
    off_branch.id = "archived-branch".to_string();
    source.append_journal_archive(&id, &[&off_branch]).unwrap();
    source
        .save_session_goal(
            &id,
            Some(
                &serde_json::from_value(serde_json::json!({
                    "objective": "ship it", "status": "active"
                }))
                .unwrap(),
            ),
        )
        .unwrap();
    let archive = root.path().join("session.tar.xz");
    export(&source, &id, &archive);
    Fixture {
        _root: root,
        source,
        target,
        archive,
        id,
    }
}

fn export(manager: &SessionManager, id: &str, output: &Path) {
    write_session_archive(
        &manager.load_session_snapshot(id).unwrap(),
        Some(&manager.sessions_dir),
        output,
        SessionArchiveOptions {
            overwrite: true,
            ..Default::default()
        },
    )
    .unwrap();
}

fn store_listing(manager: &SessionManager) -> Vec<String> {
    fn visit(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, out);
            } else {
                out.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    visit(&manager.sessions_dir, &manager.sessions_dir, &mut out);
    out.retain(|name| !name.starts_with(LATE_USAGE_DIR));
    out.sort();
    out
}

fn members(archive: &Path) -> Vec<Member> {
    let file = fs::File::open(archive).unwrap();
    tar::Archive::new(liblzma::read::XzDecoder::new(file))
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            let name = entry.path().unwrap().display().to_string();
            (name, EntryType::Regular, bytes)
        })
        .collect()
}

fn pack(members: &[Member], output: &Path) {
    let mut encoder = liblzma::write::XzEncoder::new(fs::File::create(output).unwrap(), 1);
    for (name, kind, bytes) in members {
        let mut header = tar::Header::new_gnu();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o600);
        if *kind == EntryType::Symlink {
            header.set_link_name("/etc/hosts").unwrap();
        }
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        encoder.write_all(header.as_bytes()).unwrap();
        encoder.write_all(bytes).unwrap();
        encoder
            .write_all(&vec![0; bytes.len().next_multiple_of(512) - bytes.len()])
            .unwrap();
    }
    encoder.write_all(&[0; 1024]).unwrap();
    encoder.finish().unwrap();
}

fn edit_manifest(members: &mut [Member], edit: impl FnOnce(&mut serde_json::Value)) {
    let manifest = members
        .iter_mut()
        .find(|member| member.0 == "manifest.json")
        .unwrap();
    let mut value = serde_json::from_slice(&manifest.2).unwrap();
    edit(&mut value);
    manifest.2 = serde_json::to_vec(&value).unwrap();
}

fn expect_rejected(fixture: &Fixture, archive: &Path, reason: &str) {
    let before = store_listing(&fixture.target);
    match fixture.target.import_session_archive(archive, false) {
        Err(SessionImportError::Rejected(message)) => {
            assert!(message.contains(reason), "{reason}: {message}");
        }
        other => panic!("{reason}: {other:?}"),
    }
    assert_eq!(store_listing(&fixture.target), before, "{reason}");
}

#[test]
fn import_restores_history_files_goal_and_lineage_then_reports_the_same_copy() {
    let f = fixture();
    let report = f.target.import_session_archive(&f.archive, false).unwrap();
    assert_eq!(report.status, SessionImportStatus::Restored);
    assert_eq!(report.session_id, f.id);
    assert_eq!((report.messages, report.files), (4, 3));
    assert!(report.checksums_verified);
    assert!(!report.parent_exists);

    let original = f.source.load_session_snapshot(&f.id).unwrap();
    let restored = f.target.load_session_snapshot(&f.id).unwrap();
    assert_eq!(restored.messages, history());
    assert_eq!(restored.journal, original.journal);
    assert_eq!(
        restored.metadata.parent_session_id.as_deref(),
        Some("parent-1")
    );
    assert_eq!(restored.metadata.forked_from_message_count, Some(2));
    assert_eq!(
        f.target.load_journal_archive(&f.id).unwrap(),
        f.source.load_journal_archive(&f.id).unwrap()
    );
    assert_eq!(
        f.target.load_session_goal(&f.id).unwrap(),
        f.source.load_session_goal(&f.id).unwrap()
    );
    for name in ["artifacts/art_call_1.txt", "mcp-media/clip.wav"] {
        assert_eq!(
            fs::read(f.target.sessions_dir.join(&f.id).join(name)).unwrap(),
            fs::read(f.source.sessions_dir.join(&f.id).join(name)).unwrap()
        );
    }

    let before = store_listing(&f.target);
    f.target
        .set_session_archived(&f.id, true, SessionMutator::External)
        .unwrap();
    let again = f.target.import_session_archive(&f.archive, false).unwrap();
    assert_eq!(again.status, SessionImportStatus::AlreadyExists);
    assert_eq!(store_listing(&f.target), before);
}

#[test]
fn import_recognizes_a_compacted_session_and_never_shadows_it() {
    let f = fixture();
    f.target.import_session_archive(&f.archive, false).unwrap();
    f.target
        .set_session_archived(&f.id, true, SessionMutator::External)
        .unwrap();
    let options = CompactOptions {
        apply: true,
        min_idle: std::time::Duration::ZERO,
        budget: std::time::Duration::from_secs(60),
    };
    let compact = || {
        let report = f.target.compact_sessions(&options, || false).unwrap();
        assert_eq!(report.changed, 1, "{report:?}");
    };
    let flat = f.target.sessions_dir.join(format!("{}.json", f.id));
    compact();
    assert!(!flat.exists());
    let again = f.target.import_session_archive(&f.archive, false).unwrap();
    assert_eq!(again.status, SessionImportStatus::AlreadyExists);
    assert!(!flat.exists());

    f.target
        .rename_session(&f.id, "changed here", SessionMutator::External)
        .unwrap();
    compact();
    assert!(matches!(
        f.target.import_session_archive(&f.archive, false),
        Err(SessionImportError::Conflict { .. })
    ));
    assert!(!flat.exists());
}

#[test]
fn import_preserves_approval_history_and_long_media_names_exactly_once() {
    use crate::approval_log::{ApprovalOutcome, ApprovalReceipt};
    let f = fixture();
    let receipts = vec![
        ApprovalReceipt::asked("call_1", "bash"),
        ApprovalReceipt::decided("call_1", ApprovalOutcome::ApprovedOnce),
        ApprovalReceipt::asked("pending", "read_file"),
    ];
    for receipt in &receipts {
        f.source
            .approval_receipt_store()
            .append(&f.id, receipt)
            .unwrap();
    }
    let name = format!("mcp-media/{}.png", "image-".repeat(23));
    fs::write(f.source.sessions_dir.join(&f.id).join(&name), b"image").unwrap();
    export(&f.source, &f.id, &f.archive);
    for expected in [
        SessionImportStatus::Restored,
        SessionImportStatus::AlreadyExists,
    ] {
        let result = f.target.import_session_archive(&f.archive, false).unwrap();
        assert_eq!(result.status, expected);
        assert_eq!(
            f.target
                .load_session_snapshot(&f.id)
                .unwrap()
                .approval_receipts,
            receipts
        );
        assert_eq!(
            fs::read(f.target.sessions_dir.join(&f.id).join(&name)).unwrap(),
            b"image"
        );
        let replay = f.target.replay_approvals(&f.id).unwrap();
        assert_eq!(replay.completed.len(), 1);
        assert_eq!(replay.unmatched_asks, receipts[2..]);
    }
}

#[test]
fn import_refuses_a_changed_session_and_copies_only_when_asked() {
    let f = fixture();
    f.target.import_session_archive(&f.archive, false).unwrap();
    let mut changed = f.target.load_session_snapshot(&f.id).unwrap();
    changed.metadata.title = "changed here".to_string();
    f.target.save_session(&changed).unwrap();
    let document = f.target.sessions_dir.join(format!("{}.json", f.id));
    let before = fs::read(&document).unwrap();
    assert!(matches!(
        f.target.import_session_archive(&f.archive, false),
        Err(SessionImportError::Conflict { .. })
    ));
    assert_eq!(fs::read(&document).unwrap(), before);

    let copied = f.target.import_session_archive(&f.archive, true).unwrap();
    assert_eq!(copied.status, SessionImportStatus::Copied);
    assert_ne!(copied.session_id, f.id);
    assert_eq!(copied.source_session_id, f.id);
    assert_eq!(fs::read(&document).unwrap(), before);
    let copy = f.target.load_session_snapshot(&copied.session_id).unwrap();
    assert_eq!(copy.messages, history());
    assert_eq!(copy.artifacts[0].session_id, copied.session_id);
    let evidence: serde_json::Value = serde_json::from_slice(
        &fs::read(
            f.target
                .sessions_dir
                .join(&copied.session_id)
                .join("artifacts/art_call_1.evidence.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(evidence["origin_session"], copied.session_id.as_str());
}

#[test]
fn import_brings_back_a_deleted_session_and_leaves_an_open_one_alone() {
    let f = fixture();
    f.source.delete_session(&f.id).unwrap();
    let report = f.source.import_session_archive(&f.archive, false).unwrap();
    assert_eq!(report.status, SessionImportStatus::Restored);
    assert_eq!(
        f.source.load_session_snapshot(&f.id).unwrap().messages,
        history()
    );
    f.source.delete_session(&f.id).unwrap();

    let lease = f.target.hold_live_lease_elsewhere(&f.id);
    assert!(matches!(
        f.target.import_session_archive(&f.archive, false),
        Err(SessionImportError::Busy { .. })
    ));
    assert!(store_listing(&f.target).is_empty());
    drop(lease);
}

#[test]
fn import_undoes_every_step_when_a_later_step_fails() {
    let f = fixture();
    fs::write(
        f.target.sessions_dir.join(SESSION_GOALS_DIR),
        "not a folder",
    )
    .unwrap();
    let before = store_listing(&f.target);
    assert!(f.target.import_session_archive(&f.archive, false).is_err());
    assert_eq!(store_listing(&f.target), before);
    fs::remove_file(f.target.sessions_dir.join(SESSION_GOALS_DIR)).unwrap();
    assert_eq!(
        f.target
            .import_session_archive(&f.archive, false)
            .unwrap()
            .status,
        SessionImportStatus::Restored
    );
}

#[test]
fn import_rejects_tampered_archives_without_writing() {
    let f = fixture();
    let good = members(&f.archive);
    let bad = f.archive.with_file_name("bad.tar.xz");
    let cases: Vec<Case> = vec![
        case("session.json does not match its checksum", |m| {
            let body = &mut m[0].2;
            let at = body.windows(4).position(|w| w == b"done").unwrap();
            body[at..at + 4].copy_from_slice(b"gone");
        }),
        case("does not have its recorded size", |m| m[0].2.push(b' ')),
        case("is listed but missing", |m| {
            m.retain(|member| !member.0.ends_with(".wav"))
        }),
        case("is not listed in its manifest", |m| {
            m.push(("artifacts/extra".into(), EntryType::Regular, vec![1]))
        }),
        case("more than once", |m| m.push(m[0].clone())),
        case("unsafe path", |m| {
            m.push(("artifacts/../../x".into(), EntryType::Regular, vec![1]))
        }),
        case("unsafe path", |m| {
            m.push(("/tmp/x".into(), EntryType::Regular, vec![1]))
        }),
        case("link, folder or special entry", |m| {
            m.push(("artifacts/link".into(), EntryType::Symlink, vec![]))
        }),
        case("link, folder or special entry", |m| {
            m.push(("x".into(), EntryType::GNULongName, vec![b'a'; 9000]))
        }),
        case("unexpected file", |m| {
            m.push(("notes.txt".into(), EntryType::Regular, vec![1]))
        }),
        case("manifest.json is missing", |m| {
            m.retain(|member| member.0 != "manifest.json")
        }),
        case("update Codewhale", |m| {
            edit_manifest(m, |v| v["archive_format_version"] = 2.into())
        }),
        case("no supported format version", |m| {
            edit_manifest(m, |v| v["archive_format_version"] = 0.into())
        }),
        case("session id is not valid", |m| {
            edit_manifest(m, |v| v["session"]["id"] = "../evil".into())
        }),
        case("session id is not valid", |m| {
            edit_manifest(m, |v| v["session"]["id"] = "--yolo".into())
        }),
        case("session id is not valid", |m| {
            edit_manifest(m, |v| v["session"]["id"] = "Checkpoints".into())
        }),
        case("session id is not valid", |m| {
            edit_manifest(m, |v| v["session"]["id"] = "session_boot_owners".into())
        }),
        case("checksums for only some files", |m| {
            edit_manifest(m, |v| {
                v["members"][0].as_object_mut().unwrap().remove("sha256");
            });
        }),
    ];
    for (reason, tamper) in cases {
        let mut edited = good.clone();
        tamper(&mut edited);
        pack(&edited, &bad);
        expect_rejected(&f, &bad, reason);
    }

    let mut clash = good.clone();
    edit_manifest(&mut clash, |v| {
        let mut member = v["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["name"] == "mcp-media/clip.wav")
            .unwrap()
            .clone();
        member["name"] = "mcp-media/clip.wav/inner".into();
        v["members"].as_array_mut().unwrap().push(member);
    });
    clash.push((
        "mcp-media/clip.wav/inner".into(),
        EntryType::Regular,
        b"RIFF".to_vec(),
    ));
    pack(&clash, &bad);
    expect_rejected(&f, &bad, "cannot be stored next to");

    let bytes = fs::read(&f.archive).unwrap();
    fs::write(&bad, &bytes[..bytes.len() / 2]).unwrap();
    expect_rejected(&f, &bad, "damaged");
    let mut flipped = bytes.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0xff;
    fs::write(&bad, &flipped).unwrap();
    expect_rejected(&f, &bad, "");
    fs::write(&bad, [bytes.as_slice(), b"tail"].concat()).unwrap();
    expect_rejected(&f, &bad, "unexpected data");
    fs::write(&bad, "plain text").unwrap();
    expect_rejected(&f, &bad, "damaged");
    expect_rejected(&f, &f.archive.with_file_name("missing.tar.xz"), "");
}

#[test]
fn import_stops_a_decompression_bomb_before_writing() {
    let f = fixture();
    let bad = f.archive.with_file_name("bomb.tar.xz");
    let mut encoder = liblzma::write::XzEncoder::new(fs::File::create(&bad).unwrap(), 0);
    let mut header = tar::Header::new_gnu();
    header.set_path("artifacts/zeros").unwrap();
    header.set_size(1 << 28);
    header.set_cksum();
    encoder.write_all(header.as_bytes()).unwrap();
    let block = vec![0; 1 << 20];
    for _ in 0..32 {
        encoder.write_all(&block).unwrap();
    }
    encoder.finish().unwrap();
    expect_rejected(&f, &bad, "far more data");
}

#[test]
fn import_accepts_an_older_archive_without_checksums() {
    let f = fixture();
    let old = f.archive.with_file_name("old.tar.xz");
    let mut edited = members(&f.archive);
    edit_manifest(&mut edited, |value| {
        for member in value["members"].as_array_mut().unwrap() {
            member.as_object_mut().unwrap().remove("sha256");
        }
    });
    pack(&edited, &old);
    let report = f.target.import_session_archive(&old, false).unwrap();
    assert_eq!(report.status, SessionImportStatus::Restored);
    assert!(!report.checksums_verified);
}
