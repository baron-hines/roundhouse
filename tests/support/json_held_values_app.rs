//! The app `json_held_values`'s Ruby lane (emit_and_run) and Spinel lane (spinel_toolchain) both run.

use super::emit_and_run;

pub fn app(store: bool) -> emit_and_run::Overlay {
    let declare = if store { "  serialize :meta, coder: JSON\n  store :prefs, coder: JSON\n" } else { "  serialize :meta, coder: JSON\n" };
    let prefs = if store {
        r##"    n = Note.find(Note.create!(name: "s", prefs: { "tags" => ["x"] }).id)
    n.prefs[:tags] << "y"
    check("a store's Array changed in place is a change", n.changed == ["prefs"])
    n.save!
    check("save writes it", Note.find(n.id).prefs[:tags] == ["x", "y"])
    f = Note.find(Note.create!(name: "f", prefs: { "a" => 1, "b" => nil, "c" => { "d" => 2 } }).id)
    # By String keys: on Spinel a store's reader is untyped, and Hash's own filters answer a plain Hash there.
    ones = f.prefs.select { |key, value| key == "a" || value.nil? }
    check("a store's entries are filtered", ones == { "a" => 1, "b" => nil } && f.prefs.reject { |_, value| value == 1 }.keys == ["b", "c"])
    ones["e"] = 3
    h = ActiveSupport::HashWithIndifferentAccess.new({ a: 1, "b" => nil, c: { d: 2 } })
    some = h.select { |key, value| key == "a" || value.nil? }
    check("select answers an indifferent Hash", some == { "a" => 1, "b" => nil } && some[:a] == 1 && some.key?(:b))
    check("so does filter", h.filter { |_, value| value == 1 }[:a] == 1)
    rest = h.reject { |_, value| value == 1 }
    check("so does reject", rest.keys == ["b", "c"] && rest[:c][:d] == 2 && h.keys == ["a", "b", "c"])
    check("the store keeps its entries", f.prefs.keys == ["a", "b", "c"] && !f.changed?)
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
        .write("app/models/json_held_values_probe.rb", &format!(r##"module JsonHeldValuesProbe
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

pub const SCRIPT: &str = "JsonHeldValuesProbe.run\nputs \"probe passed\"\n";
