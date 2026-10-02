//! Human approval must not turn an unrelated or mandatory-denied operation into Allow.
#![forbid(unsafe_code)]

use opencode_rk_security::{
    Decision, FileAction, OperationIntent, PermissionBroker, PermissionRule, PermissionSet,
    RuleEffect, SecurityPolicy,
};
use std::path::PathBuf;
use tempfile::tempdir;

fn write(path: PathBuf) -> OperationIntent {
    OperationIntent::File {
        action: FileAction::Write,
        path,
    }
}

#[test]
fn approval_generation_is_bound_to_exact_operation_and_policy_generation() {
    let root = tempdir().unwrap();
    let other = tempdir().unwrap();
    let broker = PermissionBroker::new(SecurityPolicy::lean_default(root.path()));
    let generation = broker.generation();
    let approved = write(root.path().join("approved.txt"));
    let outside = write(other.path().join("outside.txt"));

    assert_eq!(broker.authorize(&approved), Decision::Allow);
    assert!(matches!(
        broker.authorize_human_approved(&approved, generation),
        Decision::Allow
    ));
    assert!(matches!(
        broker.authorize(&outside),
        Decision::RequireHuman { .. }
    ));

    let changed = broker.with_policy(SecurityPolicy::lean_default(other.path()));
    assert_ne!(changed.generation(), generation);
    assert!(matches!(
        changed.authorize_human_approved(&outside, generation),
        Decision::RequireHuman { .. }
    ));
}

#[test]
fn human_approval_cannot_bypass_explicit_deny_or_mandatory_protected_paths() {
    let root = tempdir().unwrap();
    let other = tempdir().unwrap();
    let outside_path = other.path().join("explicit.txt");
    let pattern = format!("{}/*", other.path().to_string_lossy());
    let broker = PermissionBroker::new(SecurityPolicy::lean_default(root.path())).with_permissions(
        PermissionSet::new(vec![PermissionRule::new(pattern, RuleEffect::Deny)]),
    );
    let generation = broker.generation();
    let explicit = write(outside_path);
    assert!(matches!(broker.authorize(&explicit), Decision::Deny { .. }));
    assert!(matches!(
        broker.authorize_human_approved(&explicit, generation),
        Decision::Deny { .. }
    ));

    let secret = write(PathBuf::from("/etc/shadow"));
    assert!(matches!(
        broker.authorize_human_approved(&secret, generation),
        Decision::Deny { .. }
    ));
}
