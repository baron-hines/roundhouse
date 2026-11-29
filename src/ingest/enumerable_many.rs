//! ActiveSupport's `Enumerable#many?` on a class of the program that includes `Enumerable` (mission_control's
//! `IdentifiedElements`, whose `application.servers.many?` picks the server tabs). Rails 8.1.4 adds `many?` to
//! `Enumerable` itself, so every includer answers it; the runtimes cannot reopen `Enumerable`, so each such class gets
//! the method, written as ActiveSupport's: without a block, more than one element; with one, more than one element the
//! block accepts, stopping at the second.
//!
//! Not a class that defines its own `many?`, which Ruby finds before the module's.

use crate::app::App;
use crate::dialect::MethodReceiver;

const SOURCE: &str = "class GeneratedEnumerableMany\n  def many?\n    return to_a.length > 1 unless block_given?\n\n    count = 0\n    each do |item|\n      count += 1 if yield(item)\n      return true if count > 1\n    end\n    false\n  end\nend\n";

pub(crate) fn add_many(app: &mut App) {
    let wants = |lc: &crate::dialect::LibraryClass| {
        !lc.is_module
            && lc.includes.iter().any(|m| m.0.as_str().trim_start_matches("::") == "Enumerable")
            && !lc.methods.iter().any(|m| m.name.as_str() == "many?" && m.receiver == MethodReceiver::Instance)
    };
    if !app.library_classes.iter().any(wants) {
        return;
    }
    let Ok(Some(generated)) = super::library_class::ingest_library_class(SOURCE.as_bytes(), "<enumerable_many>") else { return };
    for lc in app.library_classes.iter_mut().filter(|lc| wants(lc)) {
        for method in &generated.methods {
            let mut method = method.clone();
            method.enclosing_class = Some(lc.name.0.clone());
            lc.methods.push(method);
        }
    }
}
