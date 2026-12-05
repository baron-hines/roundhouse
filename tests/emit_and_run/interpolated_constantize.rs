//! An interpolated `safe_constantize` answers one of the classes its literal parts fit, or nil. Untyped, the
//! relation built on it took the type a shared helper's other caller gave it, and `map(&:job)` was refused
//! against that class.

use super::interpolated_constantize_app::{app, SCRIPT};
use roundhouse::project::BuildTarget;

#[test]
fn a_relation_on_an_interpolated_constantize_keeps_its_classes() {
    let (emitted, errors) = app().emit(BuildTarget::Ruby);
    assert!(errors.is_empty(), "{errors:#?}");
    let sig = std::fs::read_to_string(emitted.join("sig/app/models/comment_finder.rbs")).unwrap();
    assert!(sig.contains("def execution_class_by_status: () -> (singleton(Comment) | singleton(FirstComment) | singleton(SecondComment) | nil)"), "{sig}");
    let run = app().run_ruby(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("interpolated constantize passed"), "{}", run.stdout);
}
