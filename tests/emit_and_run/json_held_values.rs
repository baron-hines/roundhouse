//! A JSON attribute's reads answer one value per record, as Rails keeps one per attribute: an Array changed in place
//! inside a json column, a `serialize …, coder: JSON` column or a `store` is a change `save` writes, on an insert as on
//! an update; `reload` drops an unsaved one, and a value the attribute has since replaced is not written. The
//! expected values are ActiveRecord 8.1.4's answers.

use super::emit_and_run;

fn app(store: bool) -> emit_and_run::Overlay {
    let declare = if store { "  serialize :meta, coder: JSON\n  store :prefs, coder: JSON\n" } else { "  serialize :meta, coder: JSON\n" };
    let prefs = if store {
        r##"    n = Note.find(Note.create!(name: "s", prefs: { "tags" => ["x"] }).id)
    n.prefs[:tags] << "y"
    check("a store's Array changed in place is a change", n.changed == ["prefs"])
    n.save!
    check("save writes it", Note.find(n.id).prefs[:tags] == ["x", "y"])
    z = Note.find(Note.create!(name: "z").id)
    z.prefs[:a] = 1
    z.reload
    check("reload over NULL drops an unsaved change", z.prefs == {} && !z.changed?)
"##
    } else {
        ""
    };
    emit_and_run::empty_app()
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/note.rb", &format!("class Note < ApplicationRecord\n{declare}end\n"))
        .write("app/models/probe.rb", &format!(r##"module Probe
  def self.check(label, ok)
    raise "#{{label}} differs from Rails" unless ok
  end

  def self.run
    n = Note.create!(name: "a", meta: {{ "tags" => ["x"] }}, data: {{ "tags" => ["x"] }})
    n = Note.find(n.id)
    check("a read is no change", n.data["tags"] == ["x"] && n.meta["tags"] == ["x"] && !n.changed?)
    n.meta["tags"] << "y"
    n.data["tags"] << "y"
    check("Arrays changed in place are changes", n.changed == ["meta", "data"])
    n.save!
    check("nothing is pending after the save", !n.changed?)
    r = Note.find(n.id)
    check("save writes them", r.meta["tags"] == ["x", "y"] && r.data["tags"] == ["x", "y"])
    r.data["tags"] << "z"
    r.reload
    check("reload drops an unsaved change", r.data["tags"] == ["x", "y"] && !r.changed?)
    held = r.meta
    r.meta = {{ "tags" => [] }}
    held["tags"] << "late"
    r.save!
    check("a value the attribute replaced is not written", Note.find(r.id).meta == {{ "tags" => [] }})
    fresh = Note.new(name: "b", data: {{}})
    fresh.data["k"] = 1
    fresh.save!
    check("an insert writes a change in place", Note.find(fresh.id).data == {{ "k" => 1 }})
{prefs}  end
end
"##))
        .write("db/schema.rb", r##"ActiveRecord::Schema.define do
  create_table "notes", force: :cascade do |t|
    t.string "name"
    t.text "meta"
    t.json "data"
    t.text "prefs"
  end
end
"##)
}

const SCRIPT: &str = "Probe.run\nputs \"probe passed\"\n";

#[test]
fn json_values_changed_in_place_are_saved() {
    let run = app(true).run_ruby(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("probe passed"), "{}", run.stdout);
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn json_values_changed_in_place_are_saved_on_spinel() {
    let run = app(false).run_spinel_with_db(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("probe passed"), "{}", run.stdout);
}
