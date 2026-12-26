use super::*;
use crate::git_guard::{Budget, GitProtection};

fn root(read_only: Vec<PathBuf>, pinned: Vec<PathBuf>) -> WritableRoot {
    WritableRoot {
        root: PathBuf::from("/work"),
        read_only_subpaths: Vec::new(),
        git: GitProtection {
            read_only,
            pinned,
            ..GitProtection::default()
        },
    }
}

#[test]
fn nothing_to_protect_adds_no_rule() {
    assert_eq!(denial(&[root(Vec::new(), Vec::new())]), "");
}

#[test]
fn neighbours_share_a_rule_and_odd_names_get_their_own() {
    let settings = |name: &str| PathBuf::from(format!("/work/{name}/.git/config"));
    let rules = denial(&[root(
        vec![settings("one"), settings("two.x"), settings("odd(\"")],
        Vec::new(),
    )]);
    assert_eq!(rules.matches("require-all").count(), 1, "{rules}");
    assert!(rules.contains("(one|two\\.x)"), "{rules}");
    assert!(
        rules.contains("(subpath \"/work/odd(\\\"/.git/config\")"),
        "{rules}"
    );
}

#[test]
fn a_pattern_never_grows_past_what_seatbelt_takes() {
    let pinned = (0..200)
        .map(|number| PathBuf::from(format!("/work/{}-{number}", "long".repeat(10))))
        .collect();
    let rules = denial(&[root(Vec::new(), pinned)]);
    let longest = rules
        .split("#\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::len)
        .max();
    assert!(longest.is_some_and(|length| length < 1000), "{longest:?}");
}

#[test]
fn a_full_budget_of_repositories_still_compiles() {
    for length in [4, 16] {
        let mut budget = Budget::default();
        let mut folders = BTreeSet::new();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        while !budget.is_spent() {
            let name: String = (0..length)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    char::from_digit((seed % 36) as u32, 36).expect("digit")
                })
                .collect();
            let folder = PathBuf::from("/work").join(name);
            budget.charge_rule(&folder);
            folders.insert(folder);
        }
        let entries = [
            ".git/hooks",
            ".git/config",
            ".git/commondir",
            ".git/config.worktree",
        ];
        let read_only = folders
            .iter()
            .flat_map(|folder| entries.map(|entry| folder.join(entry)))
            .collect();
        let pinned = folders
            .iter()
            .flat_map(|folder| [folder.clone(), folder.join(".git")])
            .collect();
        let rules = denial(&[root(read_only, pinned)]);
        let run = std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &format!("(version 1)\n(allow default){rules}")])
            .arg("/usr/bin/true")
            .output()
            .expect("run sandbox-exec");
        assert!(
            run.status.success(),
            "{} repositories with {length}-letter names: {}",
            folders.len(),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn a_closed_folder_leaves_writable_roots_in_it_open() {
    let mut outer = root(Vec::new(), Vec::new());
    outer.git.closed = vec![PathBuf::from("/work/.git/worktrees")];
    let mut inner = root(Vec::new(), Vec::new());
    inner.root = PathBuf::from("/work/.git/worktrees/side");
    let rules = denial(&[outer, inner]);
    assert!(
        rules.contains("(require-not (require-any (subpath \"/work/.git/worktrees/side\")))"),
        "{rules}"
    );
}
