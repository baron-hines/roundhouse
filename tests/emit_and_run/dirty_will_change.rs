//! `<col>_will_change!` answers ActiveModel::Dirty's: the column is pending with its value unchanged, so the next
//! save writes it over what another copy of the row wrote, and the mark ends with that save or with
//! `clear_<col>_change`. A plain class sends it on a record it was handed, which is demand for it as a model body's
//! send is. The expected values are ActiveRecord 8.1.4's answers.

use super::emit_and_run;

fn app() -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write("app/models/application_record.rb", r##"class ApplicationRecord < ActiveRecord::Base
  self.abstract_class = true
end
"##)
        .write("app/models/run.rb", r##"class Run < ApplicationRecord
end
"##)
        .write("app/models/launcher.rb", r##"class Launcher
  def self.restart(run)
    run.answered_at_will_change!
    run.update!(name: "restarted", answered_at: nil)
  end

  def self.mark(run)
    run.name_will_change!
  end

  def self.clear(run)
    run.clear_name_change
  end

  def self.pending(run)
    run.name_changed?
  end
end
"##)
        .write("app/models/probe.rb", r##"module Probe
  def self.check(label, ok)
    raise "#{label} differs from Rails" unless ok
  end

  def self.run
    run = Run.create!(name: "first")
    Run.find(run.id).update!(answered_at: Time.now.utc)
    Launcher.restart(run)
    check("the marked column is written though it reads nil", Run.find(run.id).answered_at.nil?)
    check("and is saved as unchanged", run.saved_changes.key?("answered_at") && !run.changed?)
    Run.find(run.id).update!(answered_at: Time.now.utc)
    run.update!(name: "again", answered_at: nil)
    check("an unmarked nil over nil is not written", !Run.find(run.id).answered_at.nil?)
    Launcher.mark(run)
    check("a mark is pending", Launcher.pending(run) && run.changed?)
    check("as the unchanged pair", run.changes_to_save["name"] == ["again", "again"])
    run.save!
    check("the save ends the mark", !Launcher.pending(run) && run.saved_changes["name"] == ["again", "again"])
    Launcher.mark(run)
    Launcher.clear(run)
    check("clear forgets the mark", !run.changed?)
    Launcher.mark(run)
    run.name = "second"
    check("an assignment after the mark", run.changes_to_save["name"] == ["again", "second"])
  end
end
"##)
        .write("db/schema.rb", r##"ActiveRecord::Schema.define do
  create_table "runs", force: :cascade do |t|
    t.string "name"
    t.datetime "answered_at"
  end
end
"##)
}

const SCRIPT: &str = "Probe.run\nputs \"probe passed\"\n";

#[test]
fn will_change_bang_marks_the_column_for_the_next_save() {
    let run = app().run_ruby(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("probe passed"), "{}", run.stdout);
}

#[test]
fn will_change_bang_marks_the_column_for_the_next_save_on_spinel() {
    let run = app().run_spinel_with_db(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("probe passed"), "{}", run.stdout);
}
