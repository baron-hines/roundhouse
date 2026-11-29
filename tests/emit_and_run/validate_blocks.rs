//! `validate do … end` and `validates_each … do |record, attr, value| … end` (lobsters' `Story`, `Comment`,
//! `Invitation`, `UsernameAttribute`): each runs as Rails runs it, in declaration order, the first on the record
//! (`instance_exec`, the record passed to a block that takes it), the second once per attribute with its value,
//! skipping nil under `allow_nil:`, gated by `on:`. They were dropped from the output. `WANT` is Rails 8.1.4's answer.

use super::emit_and_run;

const MODEL: &str = r#"class Widget < ApplicationRecord
  validate do
    errors.add(:base, "needs a name") if name.to_s.strip == ""
  end

  validate(on: :create) do |record|
    record.errors.add(:code, "is taken") if record.code == "dup"
  end

  validates_each :name, :code do |record, attr, value|
    record.errors.add(attr, "starts with x") if value.to_s.start_with?("x")
  end

  validates_each :code, allow_nil: true do |record, _attr, value|
    record.errors.add(:code, "is too long") if value.length > 3
  end
end
"#;

const APPLICATION_RECORD: &str = "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n";

const SCHEMA: &str = r#"ActiveRecord::Schema.define do
  create_table "widgets", force: :cascade do |t|
    t.string "name"
    t.string "code"
  end
end
"#;

const WANT: &str = r#"[["needs a name"], ["Code is taken", "Name starts with x"], ["Code starts with x", "Code is too long"], []]"#;

fn app() -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write("app/models/application_record.rb", APPLICATION_RECORD)
        .write("db/schema.rb", SCHEMA)
        .write("app/models/widget.rb", MODEL)
}

const SCRIPT: &str = r#"def errors_for(attrs)
  w = Widget.new(**attrs)
  w.valid?
  w.errors.to_a
end
saved = Widget.new(name: "ok", code: "ok")
raise "not saved: #{saved.errors.to_a.inspect}" unless saved.save
saved.code = "dup"
saved.valid?
got = [errors_for({}), errors_for({name: "xa", code: "dup"}), errors_for({name: "ok", code: "xlong"}), saved.errors.to_a]
"#;

#[test]
fn validate_and_validates_each_blocks_run_as_rails_runs_them() {
    app()
        .run_ruby(&format!("{SCRIPT}raise \"errors: #{{got.inspect}}\" unless got.inspect == {WANT:?}\nputs \"validate blocks passed\"\n"))
        .assert_passes();
}

// Not the saved record on Spinel: this app's tree there has no database to save it to.
#[test]
#[ignore = "requires the Spinel toolchain"]
fn validate_and_validates_each_blocks_run_as_rails_runs_them_on_spinel() {
    let unsaved = &WANT[..WANT.len() - ", []]".len()];
    app()
        .run_spinel(&format!(
            "def errors_for(attrs)\n  w = Widget.new(**attrs)\n  w.valid?\n  w.errors.to_a\nend\ngot = [errors_for({{}}), errors_for({{name: \"xa\", code: \"dup\"}}), errors_for({{name: \"ok\", code: \"xlong\"}})]\nraise \"errors: #{{got.inspect}}\" unless got.inspect == {:?}\nputs \"validate blocks passed\"\n",
            format!("{unsaved}]")
        ))
        .assert_passes();
}

/// A `validates_each` block that calls a method without a receiver reads the class's, as a block Rails calls (not
/// `instance_exec`s) does: it is not moved onto the record, and stays reported.
#[test]
fn a_validates_each_block_with_a_receiverless_call_stays_reported() {
    let model = MODEL.replace("if value.to_s.start_with?(\"x\")", "if value.to_s.start_with?(prefix)");
    let run = emit_and_run::empty_app()
        .write("app/models/application_record.rb", APPLICATION_RECORD)
        .write("db/schema.rb", SCHEMA)
        .write("app/models/widget.rb", &model)
        .check_errors();
    assert!(run.iter().any(|d| d.contains("validates_each")), "{run:?}");
}
