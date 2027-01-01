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
}

fn serve(replies: Vec<Reply>) -> Source {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            answer(stream, reply);
        }
    });
    Source {
        client: client(),
        base,
    }
}

fn client() -> reqwest::blocking::Client {
    codewhale_release::tls::reqwest_blocking_client_builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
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
    };
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

fn install(source: &Source, root: &Path, pack: &Pack, vad: &RemoteFile) -> Result<InstalledPack> {
    install_from(source, root, pack, vad, &mut |_, _| {}, &|_, _, _| Ok(()))
}

fn leftovers(root: &Path) -> Vec<String> {
    std::fs::read_dir(revision_dir(root))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_verified_pack_is_unpacked_and_an_installed_detector_is_not_fetched_again() {
    let root = tempfile::tempdir().unwrap();
    let packed = gz(PLAIN);
    let vad = file(VAD.name, &packed);
    let source = serve(vec![
        Reply::Whole(packed.clone()),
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
        let error = install(&source, root.path(), &pack, &file(VAD.name, &good)).unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(leftovers(root.path()).is_empty(), "{expected}");
        assert!(installed_in(root.path()).is_empty());
    }
}

#[test]
fn an_unreachable_server_or_a_pack_that_does_not_load_installs_nothing() {
    let good = gz(PLAIN);
    let vad = file(VAD.name, &good);
    let root = tempfile::tempdir().unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let offline = Source {
        client: client(),
        base: format!("http://{port}"),
    };
    let error = install(&offline, root.path(), &pack(&good), &vad).unwrap_err();
    assert!(
        format!("{error:#}").contains("could not reach"),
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
    for file in PACKS.iter().map(|pack| pack.file).chain([VAD]) {
        assert!(file.sha256.len() == 64 && (1..UNPACKED_PACK_MAX).contains(&file.bytes));
    }
}

#[test]
fn removing_the_last_pack_also_removes_the_detector() {
    let root = tempfile::tempdir().unwrap();
    let dir = revision_dir(root.path());
    std::fs::create_dir_all(&dir).unwrap();
    let (first, second) = (&PACKS[0], &PACKS[1]);
    for name in [VAD.name, first.file.name, second.file.name] {
        std::fs::write(dir.join(name), PLAIN).unwrap();
    }
    assert_eq!(installed_in(root.path()).len(), 2);
    assert!(remove_from(root.path(), first).unwrap());
    assert_eq!(installed_in(root.path())[0].pack, *second);
    assert!(remove_from(root.path(), second).unwrap());
    assert!(!dir.exists());
    assert!(!remove_from(root.path(), second).unwrap());
}
