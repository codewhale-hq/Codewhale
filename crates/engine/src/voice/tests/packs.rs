use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};

use super::*;

const PLAIN: &[u8] = b"fixture speech pack contents";

fn gz(plain: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

fn leaked(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn file(name: &'static str, packed: &[u8]) -> RemoteFile {
    RemoteFile {
        name,
        bytes: packed.len() as u64,
        sha256: leaked(hex_bytes(Sha256::digest(packed))),
    }
}

fn detector(packed: &[u8]) -> Detector {
    Detector {
        file: file(VAD.file.name, packed),
        unpacked_sha256: leaked(hex_bytes(Sha256::digest(PLAIN))),
    }
}

fn pack(packed: &[u8]) -> Pack {
    Pack {
        name: "xx",
        languages: &["xx"],
        file: file("xx.tzf", packed),
    }
}

enum Reply {
    Whole(Vec<u8>),
    Unsized(Vec<u8>),
    CutAfter(Vec<u8>, usize),
    Status(&'static str),
    Redirect(String),
}

fn serve(replies: Vec<Reply>) -> Source {
    serve_on("127.0.0.1", replies)
}

fn serve_on(host: &str, replies: Vec<Reply>) -> Source {
    let listener = TcpListener::bind((host, 0)).unwrap();
    let base = format!("http://{host}:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            answer(stream, reply);
        }
    });
    local_source(base)
}

fn local_source(base: String) -> Source {
    Source {
        base,
        network: allowing(DecisionToml::Deny, &["127.0.0.1"]),
        private: PrivateTargets::TypedLocalHosts,
        redirect: |_| Ok(()),
    }
}

fn allowing(default: DecisionToml, hosts: &[&str]) -> NetworkPolicy {
    NetworkPolicy {
        default,
        allow: hosts.iter().map(|host| host.to_string()).collect(),
        audit: false,
        ..NetworkPolicy::default()
    }
}

fn answer(mut stream: TcpStream, reply: Reply) {
    let mut request = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    while request.read_line(&mut line).is_ok_and(|read| read > 2) {
        line.clear();
    }
    let sized = |body: &[u8]| {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
    };
    let (head, body) = match reply {
        Reply::Whole(body) => (sized(&body), body),
        Reply::Unsized(body) => ("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".into(), body),
        Reply::CutAfter(body, sent) => (sized(&body), body[..sent].to_vec()),
        Reply::Status(status) => (
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            Vec::new(),
        ),
        Reply::Redirect(location) => (
            format!(
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            Vec::new(),
        ),
    };
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

fn install(source: &Source, root: &Path, pack: &Pack, vad: &Detector) -> Result<InstalledPack> {
    install_from(source, root, pack, vad, &mut |_, _| {}, &|_, _, _| Ok(()))
}

fn leftovers(root: &Path) -> Vec<String> {
    std::fs::read_dir(revision_dir(root))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_verified_pack_is_unpacked_and_intact_files_are_not_fetched_again() {
    let root = tempfile::tempdir().unwrap();
    let packed = gz(PLAIN);
    let vad = detector(&packed);
    let source = serve(vec![
        Reply::Whole(packed.clone()),
        Reply::Whole(packed.clone()),
    ]);
    let partial = revision_dir(root.path()).join(format!("{PARTIAL_PREFIX}stale"));
    std::fs::create_dir_all(partial.parent().unwrap()).unwrap();
    std::fs::write(&partial, b"left by a killed download").unwrap();
    let mut last = (0, 0);
    let installed = install_from(
        &source,
        root.path(),
        &pack(&packed),
        &vad,
        &mut |done, total| last = (done, total),
        &|_, path, vad| {
            assert_eq!(std::fs::read(path)?, PLAIN);
            assert_eq!(std::fs::read(vad)?, PLAIN);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(last, (2 * packed.len() as u64, 2 * packed.len() as u64));
    assert_eq!(std::fs::read(&installed.path).unwrap(), PLAIN);
    assert!(!partial.exists());

    install(&source, root.path(), &pack(&packed), &vad).unwrap();
    assert_eq!(leftovers(root.path()).len(), 2);
}

#[test]
fn a_failed_download_installs_nothing() {
    let good = gz(PLAIN);
    let mut altered = good.clone();
    *altered.last_mut().unwrap() ^= 1;
    let mut longer = good.clone();
    longer.extend_from_slice(b"more");
    let not_gzip = vec![7u8; good.len()];
    let cases = [
        ("SHA-256", pack(&good), Reply::Whole(altered)),
        (
            "stopped at",
            pack(&good),
            Reply::Unsized(good[..9].to_vec()),
        ),
        ("larger than", pack(&good), Reply::Unsized(longer.clone())),
        ("on the server", pack(&good), Reply::Whole(longer)),
        ("interrupted", pack(&good), Reply::CutAfter(good.clone(), 9)),
        ("503", pack(&good), Reply::Status("503 Service Unavailable")),
        (
            "decompressed",
            pack(&not_gzip),
            Reply::Whole(not_gzip.clone()),
        ),
    ];
    for (expected, pack, reply) in cases {
        let root = tempfile::tempdir().unwrap();
        let source = serve(vec![Reply::Whole(good.clone()), reply]);
        let error = install(&source, root.path(), &pack, &detector(&good)).unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(leftovers(root.path()).is_empty(), "{expected}");
        assert!(installed_in(root.path()).is_empty());
    }
}

#[test]
fn an_unreachable_server_or_a_pack_that_does_not_load_installs_nothing() {
    let good = gz(PLAIN);
    let vad = detector(&good);
    let root = tempfile::tempdir().unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let offline = local_source(format!("http://{port}"));
    let error = install(&offline, root.path(), &pack(&good), &vad).unwrap_err();
    assert!(
        format!("{error:#}").contains("could not download"),
        "{error:#}"
    );
    assert!(leftovers(root.path()).is_empty());

    let source = serve(vec![Reply::Whole(good.clone()), Reply::Whole(good.clone())]);
    let error = install_from(
        &source,
        root.path(),
        &pack(&good),
        &vad,
        &mut |_, _| {},
        &super::super::tiny::verify_loads,
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("cannot be read"), "{error:#}");
    assert!(leftovers(root.path()).is_empty());
}

#[test]
fn only_the_damaged_file_is_replaced() {
    let packed = gz(PLAIN);
    let (pack, vad) = (pack(&packed), detector(&packed));
    let sound = |_: &Pack, path: &Path, vad: &Path| {
        ensure!(std::fs::read(path)? == PLAIN && std::fs::read(vad)? == PLAIN);
        Ok(())
    };
    for damaged in [vad.file.name, pack.file.name] {
        for contents in [Some(&b"fixture speech pack CONTENTS"[..]), Some(b""), None] {
            let root = tempfile::tempdir().unwrap();
            let dir = revision_dir(root.path());
            std::fs::create_dir_all(&dir).unwrap();
            for name in [vad.file.name, pack.file.name] {
                std::fs::write(dir.join(name), PLAIN).unwrap();
            }
            match contents {
                Some(contents) => std::fs::write(dir.join(damaged), contents).unwrap(),
                None => std::fs::remove_file(dir.join(damaged)).unwrap(),
            }
            let source = serve(vec![Reply::Whole(packed.clone())]);
            let installed =
                install_from(&source, root.path(), &pack, &vad, &mut |_, _| {}, &sound).unwrap();
            assert_eq!(std::fs::read(installed.path).unwrap(), PLAIN);
            assert_eq!(std::fs::read(installed.vad).unwrap(), PLAIN);
        }
    }
}

#[test]
fn a_failed_repair_keeps_the_files_that_were_there() {
    let packed = gz(PLAIN);
    let root = tempfile::tempdir().unwrap();
    let dir = revision_dir(root.path());
    std::fs::create_dir_all(&dir).unwrap();
    for name in [VAD.file.name, "xx.tzf"] {
        std::fs::write(dir.join(name), b"damaged").unwrap();
    }
    let source = serve(vec![
        Reply::Whole(packed.clone()),
        Reply::Status("503 Service Unavailable"),
    ]);
    let error = install_from(
        &source,
        root.path(),
        &pack(&packed),
        &detector(&packed),
        &mut |_, _| {},
        &|_, path, _| {
            ensure!(std::fs::read(path)? == PLAIN);
            Ok(())
        },
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("503"), "{error:#}");
    for name in [VAD.file.name, "xx.tzf"] {
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"damaged");
    }
}

#[test]
fn a_second_install_or_a_removal_is_refused_while_an_install_runs() {
    let packed = gz(PLAIN);
    let root = tempfile::tempdir().unwrap();
    let source = serve(vec![
        Reply::Whole(packed.clone()),
        Reply::Whole(packed.clone()),
    ]);
    let (pack, vad) = (pack(&packed), detector(&packed));
    let mut refused = 0;
    install_from(
        &source,
        root.path(),
        &pack,
        &vad,
        &mut |_, _| {
            let second = install(&source, root.path(), &pack, &vad).unwrap_err();
            let removal = remove_from(root.path(), &pack).unwrap_err();
            for error in [second, removal] {
                assert!(
                    error
                        .to_string()
                        .contains("another codewhale voice command")
                );
                refused += 1;
            }
        },
        &|_, _, _| Ok(()),
    )
    .unwrap();
    assert!(refused >= 4);
    assert_eq!(leftovers(root.path()).len(), 2);
    assert!(remove_from(root.path(), &pack).unwrap());
}

#[test]
fn the_network_policy_applies_to_every_download_host() {
    let packed = gz(PLAIN);
    let (pack, vad) = (pack(&packed), detector(&packed));
    let through_redirect = |network: NetworkPolicy| {
        let root = tempfile::tempdir().unwrap();
        let file = || Reply::Whole(packed.clone());
        let target = serve_on("localhost", vec![file(), file()]).base;
        let hop = || Reply::Redirect(format!("{target}/file?signature=secret"));
        let source = Source {
            network,
            ..serve(vec![hop(), hop()])
        };
        install(&source, root.path(), &pack, &vad)
            .map(drop)
            .map_err(|error| format!("{error:#}"))
    };
    let entry = ["127.0.0.1"];
    let denied = through_redirect(allowing(DecisionToml::Deny, &entry)).unwrap_err();
    assert!(
        denied.contains("network policy denies localhost"),
        "{denied}"
    );
    assert!(!denied.contains("secret"), "{denied}");
    let prompt = through_redirect(allowing(DecisionToml::Prompt, &entry)).unwrap_err();
    assert!(
        prompt.contains("requires approval for redirect host localhost"),
        "{prompt}"
    );
    let listed = NetworkPolicy {
        deny: vec!["localhost".into()],
        ..allowing(DecisionToml::Allow, &entry)
    };
    let listed = through_redirect(listed).unwrap_err();
    assert!(
        listed.contains("network policy denies localhost"),
        "{listed}"
    );
    let first = through_redirect(allowing(DecisionToml::Deny, &[])).unwrap_err();
    assert!(first.contains("network policy denies 127.0.0.1"), "{first}");
    through_redirect(allowing(DecisionToml::Deny, &["127.0.0.1", "localhost"])).unwrap();
}

#[test]
fn the_documented_policy_covers_the_real_hosts_and_no_policy_allows_them() {
    use codewhale_net::network_policy::Decision;
    let hosts = [SOURCE_HOST, "us.aws.cdn.hf.co"];
    let decisions = |config: &str| {
        let policy = download_policy(&toml::from_str(config).unwrap());
        hosts.map(|host| policy.decide(host))
    };
    assert_eq!(decisions(""), [Decision::Allow; 2]);
    assert_eq!(
        decisions("[network]\ndefault = 'deny'\nallow = ['huggingface.co']"),
        [Decision::Allow, Decision::Deny]
    );
    assert_eq!(
        decisions("[network]\ndefault = 'deny'\nallow = ['huggingface.co', '.hf.co']"),
        [Decision::Allow; 2]
    );
}

#[test]
fn unpacking_stops_at_the_size_limit() {
    let root = tempfile::tempdir().unwrap();
    let bomb = gz(&vec![0u8; 1 << 20]);
    let error = unpack(&mut bomb.as_slice(), "bomb", root.path(), 1 << 10).unwrap_err();
    assert!(error.to_string().contains("unexpected size"));
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn redirects_stay_on_the_model_host_over_https() {
    let trusted = |url: &str| trusted_redirect(&url.parse().unwrap());
    assert!(trusted("https://us.aws.cdn.hf.co/xet-bridge-us/file"));
    assert!(trusted("https://huggingface.co/other"));
    let source = Source::pinned(NetworkPolicy::default());
    let error = (source.redirect)(&"https://example.org/file".parse().unwrap()).unwrap_err();
    assert!(error.to_string().contains("example.org"));
    for url in [
        "http://us.aws.cdn.hf.co/file",
        "https://hf.co.example.org/file",
        "https://evilhf.co/file",
        "https://user@cdn.hf.co/file",
        "https://127.0.0.1/file",
    ] {
        assert!(!trusted(url), "{url}");
    }
}

#[test]
fn every_interface_language_but_catalan_has_a_pinned_pack() {
    for locale in codewhale_localization::Locale::shipped_complete() {
        let language = super::super::normalize_language(locale.tag()).unwrap();
        assert_eq!(
            pack_for_language(&language).is_none(),
            locale.tag() == "ca",
            "{language}"
        );
    }
    assert_eq!(pack_for_language("en").unwrap().name, "en-es-it-pt");
    assert_eq!(pack_for_language("fa").unwrap().name, "fa");
    assert_eq!(pack_for_language("zh-tw").unwrap().name, "zh");
    assert_eq!(REVISION.len(), 40);
    for file in PACKS.iter().map(|pack| pack.file).chain([VAD.file]) {
        assert!(file.sha256.len() == 64 && (1..UNPACKED_PACK_MAX).contains(&file.bytes));
    }
}

#[test]
fn removing_the_last_pack_also_removes_the_detector() {
    let root = tempfile::tempdir().unwrap();
    let dir = revision_dir(root.path());
    std::fs::create_dir_all(&dir).unwrap();
    let (first, second) = (&PACKS[0], &PACKS[1]);
    for name in [VAD.file.name, first.file.name, second.file.name] {
        std::fs::write(dir.join(name), PLAIN).unwrap();
    }
    assert_eq!(installed_in(root.path()).len(), 2);
    assert!(remove_from(root.path(), first).unwrap());
    assert_eq!(installed_in(root.path())[0].pack, *second);
    assert!(remove_from(root.path(), second).unwrap());
    assert!(!dir.exists());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{PARTIAL_PREFIX}interrupted")), PLAIN).unwrap();
    assert!(!remove_from(root.path(), second).unwrap());
    assert!(!dir.exists());
}
