import argparse
import hashlib
import json
import re
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
TUI = ROOT / "crates" / "tui"
KIT = ROOT / "vendor" / "codewhale-ratatui"
MARKS = TUI / "assets" / "marks"
REVIEWED_RENDERER = "1fd375b49532eb8fce1bffde0fddefde0317ee05c6d94f8b362f4fb1c124ed79"
CATALOG = TUI / "src/tui/graphics/marks/catalog.rs"
MANIFEST = TUI / "assets/terminal-marks.json"
REVIEWED_CATALOG = "91964d46cf128f665065855b753b20b051e042cc5960c2b440bd5c926a5bcbe6"
REVIEWED_MANIFEST = "f80fc5f5cab008338fe39f39dc137f77e231f96bcf402f567ba1c7c71b82584e"
APPROVED = {
    "huggingface": (
        "huggingface", "single",
        "942cad1ccda905ac5a659dfd2d78b344fccfb84a8a3ac3721e08f488205638a0",
        "6ea884959d941d4c80100f32fcf204efa82f6c3b570c59bca9f659ec040e2b54",
    ),
    "openrouter-grape": (
        "openrouter", "light",
        "5b49593d44e6aa41011be377e182cd89e57473f1948e0dfb128f99a92adfc68d",
        "83ce1259325d37badd75e074afbde5c5c0f81846fb9010b9bcdc3aeb061f7f5c",
    ),
    "openrouter-volt": (
        "openrouter", "dark",
        "0d22462e4f2835a5a5b9000af0a55fc9238e39996100f54706e41ec45b9d1727",
        "9b82eb8111bc2bd158f379f12df5cdd56604646dde15f11838167b7ff8e2cf2e",
    ),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def terminal_marks():
    if MANIFEST.is_symlink() or digest(MANIFEST) != REVIEWED_MANIFEST:
        raise SystemExit("Terminal artwork requires an exact reviewed manifest")
    return json.loads(MANIFEST.read_text(encoding="utf-8"))


def check_registry(path):
    registry = json.loads(path.read_text(encoding="utf-8"))
    files = {item["file"]: item for item in registry["files"]}
    policy = registry["terminalIdentification"]
    for key, mark in terminal_marks().items():
        owner = mark["id"]
        decision = policy["marks"][key]
        if (owner in policy["excluded"] or decision["verdict"] != "allow"
                or decision["identity"] != owner or decision["variant"] != mark["variant"]
                or decision["pngSha256"] != mark["pngSha256"]
                or decision["sourceSha256"] != mark["sourceSha256"]):
            raise SystemExit(f"Terminal identification decision changed for {key}")
        source = decision["source"]
        if source.startswith("marks/"):
            row = files[source]
            if (row["identity"] != owner or row["source"] != mark["source"]
                    or row["sha256"] != mark["sourceSha256"]
                    or digest(path.parent.parent / source) != mark["sourceSha256"]):
                raise SystemExit(f"Terminal artwork source changed for {key}")
        elif source != mark["source"] or not source.startswith("https://"):
            raise SystemExit(f"Terminal artwork origin changed for {key}")
    for name, (owner, variant, source_hash, _) in APPROVED.items():
        identity = registry["identities"][owner]
        source = f"marks/{name}.svg"
        if (
            identity["verdict"] != "allow"
            or identity["show"][variant] != source
            or files[source]["identity"] != owner
            or files[source]["sha256"] != source_hash
            or digest(path.parent.parent / source) != source_hash
        ):
            raise SystemExit(f"Public permission or source changed for {name}")


def check_package():
    approved = {MARKS / f"{name}.png": data[3] for name, data in APPROVED.items()}
    approved.update({MARKS / f"{key}.png": mark["pngSha256"] for key, mark in terminal_marks().items()})
    if MARKS.is_symlink() or set(MARKS.iterdir()) != approved.keys():
        raise SystemExit("Terminal provider marks must exactly match the reviewed list")
    approved.update({
        TUI / "assets/mark-48.png": "8f21ec02666755d88930cb2c72755b467ae9a0296c81badee04f265749d2a734",
        TUI / "assets/mark-96.png": "d46885acb34b13526dcc142f68509ee5b0f236cc53504a4cdc00535fe928004b",
    })
    avatar = KIT / "assets/whale-girl"
    pages = json.loads((avatar / "manifest.json").read_text(encoding="utf-8"))["pages"]
    approved.update({avatar / page["file"]: page["sha256"] for page in pages})
    provenance = json.loads((KIT / "UPSTREAM.json").read_text(encoding="utf-8"))
    for name, sha in provenance["one_sea_update"]["files"].items():
        if name.startswith("vendor/codewhale-design/icons/") and name.endswith(".svg"):
            approved[KIT / name] = sha
    for path, expected in approved.items():
        if path.is_symlink() or digest(path) != expected:
            raise SystemExit(f"Unreviewed terminal image {path}")
    images = {".png", ".svg", ".webp", ".jpeg", ".jpg", ".ico", ".avif", ".gif"}
    for root in (TUI, KIT):
        if "private-beta-marks" in (root / "Cargo.toml").read_text(encoding="utf-8"):
            raise SystemExit("Private marks are unavailable in public builds")
        for path in root.rglob("*"):
            if {"node_modules", "target"}.intersection(path.relative_to(root).parts):
                continue
            if path.suffix.lower() in images and path not in approved:
                raise SystemExit(f"Unreviewed bundled terminal image {path}")
    notices = (TUI / "assets" / "PROVIDER_NOTICES.md").read_text(encoding="utf-8")
    if "Hugging Face and the Hugging Face logo are trademarks of Hugging Face, Inc." not in notices:
        raise SystemExit("Required Hugging Face trademark notice missing")


def check_renderers():
    graphics = TUI / "src" / "tui" / "graphics.rs"
    policy = graphics.with_suffix("") / "marks.rs"
    source = policy.read_text(encoding="utf-8").encode("utf-8")
    if hashlib.sha256(source).hexdigest() != REVIEWED_RENDERER:
        raise SystemExit("Review provider and maker routing before changing the public policy hash")
    if CATALOG.is_symlink() or digest(CATALOG) != REVIEWED_CATALOG:
        raise SystemExit("Review terminal logo identity and background routing before changing the catalog")
    for src in (TUI / "src").rglob("*.rs"):
        if src in (policy, CATALOG):
            continue
        text = src.read_text(encoding="utf-8")
        if src == graphics:
            text = text.replace("*icon = icon.clone().picture(Picture::Kitty(id));", "")
        if src == TUI / "src/tui/ambient_life/solid_mark.rs":
            text = text.replace('include_bytes!("../../../assets/mark-96.png")', "")
        if re.search(r"(?:\.|::)\s*(art|picture)\s*\(|LogoArt\s*::\s*new|assets/marks/|include_bytes\s*!", text):
            raise SystemExit(f"Use the permission-checked terminal logo helpers in {src}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--registry", type=Path, help="Also verify against the desktop marks registry")
    args = parser.parse_args()
    if args.registry:
        check_registry(args.registry)
    check_package()
    check_renderers()
    print("Reviewed provider and maker artwork verified")
