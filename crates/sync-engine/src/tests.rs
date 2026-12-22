use super::*;

fn snap(path: &str, content: &str, mtime: u64) -> FileSnapshot {
    FileSnapshot {
        path: path.to_string(),
        hash: FileSnapshot::hash_content(content.as_bytes()),
        mtime,
    }
}

#[test]
fn hash_content_is_blake3_hex() {
    // blake3("") known digest.
    assert_eq!(
        FileSnapshot::hash_content(b""),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    assert_eq!(FileSnapshot::hash_content(b"a").len(), 64);
}

#[test]
fn no_changes_yields_no_actions() {
    let local = vec![snap("a.md", "hello", 1), snap("b/c.md", "x", 2)];
    let remote = local.clone();
    let base = local.clone();
    assert!(diff(&local, &remote, &base).is_empty());
}

#[test]
fn local_only_file_is_push_new() {
    let local = vec![snap("new.md", "local", 1)];
    let actions = diff(&local, &[], &[]);
    assert_eq!(actions, vec![Action::PushNew(snap("new.md", "local", 1))]);
}

#[test]
fn remote_only_file_is_pull_new() {
    let remote = vec![snap("new.md", "remote", 1)];
    let actions = diff(&[], &remote, &[]);
    assert_eq!(actions, vec![Action::PullNew(snap("new.md", "remote", 1))]);
}

#[test]
fn single_side_modified_is_push_or_pull() {
    let base = vec![snap("a.md", "original", 1)];

    // Local edited, remote untouched → push.
    let local = vec![snap("a.md", "edited locally", 2)];
    let remote = base.clone();
    let actions = diff(&local, &remote, &base);
    assert_eq!(actions.len(), 1);
    assert!(matches!(actions[0], Action::PushNew(_)));

    // Remote edited, local untouched → pull.
    let local = base.clone();
    let remote = vec![snap("a.md", "edited remotely", 2)];
    let actions = diff(&local, &remote, &base);
    assert_eq!(actions.len(), 1);
    assert!(matches!(actions[0], Action::PullNew(_)));
}

#[test]
fn both_modified_is_conflict_regardless_of_mtime() {
    // Local mtime is older, but both sides moved away from base: conflict,
    // never a silent overwrite — data safety wins.
    let base = vec![snap("a.md", "original", 1)];
    let local = vec![snap("a.md", "version A", 1)];
    let remote = vec![snap("a.md", "version B", 999)];
    assert_eq!(
        diff(&local, &remote, &base),
        vec![Action::Conflict {
            path: "a.md".to_string(),
            local: snap("a.md", "version A", 1),
            remote: snap("a.md", "version B", 999),
        }]
    );
}

#[test]
fn both_sides_converged_to_same_content_is_noop() {
    let base = vec![snap("a.md", "original", 1)];
    let local = vec![snap("a.md", "merged", 5)];
    let remote = vec![snap("a.md", "merged", 4)];
    assert!(diff(&local, &remote, &base).is_empty());
}

#[test]
fn mixed_scenario_is_sorted_and_complete() {
    let base = vec![
        snap("conflict.md", "base", 1),
        snap("same.md", "same", 1),
        snap("deleted-remote.md", "base", 1),
    ];
    let local = vec![
        snap("conflict.md", "A", 2),
        snap("push.md", "local only", 1),
        snap("same.md", "same", 1),
    ];
    let remote = vec![
        snap("conflict.md", "B", 2),
        snap("pull.md", "remote only", 1),
        snap("same.md", "same", 5),
    ];
    let actions = diff(&local, &remote, &base);
    let paths: Vec<&str> = actions.iter().map(|a| a.path()).collect();
    assert_eq!(paths, vec!["conflict.md", "pull.md", "push.md"]);
    assert!(matches!(actions[0], Action::Conflict { .. }));
    assert!(matches!(actions[1], Action::PullNew(_)));
    assert!(matches!(actions[2], Action::PushNew(_)));
}

#[test]
fn diff_is_order_independent_within_a_side() {
    let a = vec![snap("1.md", "1", 1), snap("2.md", "2", 1)];
    let b = vec![snap("2.md", "2", 1), snap("1.md", "1", 1)];
    assert_eq!(diff(&a, &b, &b), diff(&b, &a, &a));
    assert!(diff(&a, &b, &b).is_empty());
}
