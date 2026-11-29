//! `find_each` / `find_in_batches` walk the rows in primary-key order whatever order the scope gave, `order:` turning
//! it round and a limit kept, and `find_in_batches` hands them on `batch_size` at a time, as ActiveRecord 8.1.4's
//! `batches.rb` does. The expected values are Rails' own.

use super::emit_and_run;

const SCRIPT: &str = r#"[5, 1, 9].each { |s| Story.create!(score: s) }
got = []
a = []
Story.order("score desc").find_each { |s| a << s.id }
got << a
a = []
Story.order(:score).find_each(order: :desc) { |s| a << s.id }
got << a
a = []
Story.order("id desc").limit(2).find_each { |s| a << s.id }
got << a
a = []
Story.where("score > 1").find_in_batches(batch_size: 1) { |b| a << b.map(&:id) }
got << a
a = []
Story.order(score: :desc).find_in_batches(batch_size: 2) { |b| a << b.map(&:id) }
got << a
raise "got: #{got.inspect}" unless got.inspect == "[[1, 2, 3], [3, 2, 1], [1, 2], [[1], [3]], [[1, 2], [3]]]"
puts "batches passed"
"#;

fn app() -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write("db/schema.rb", "ActiveRecord::Schema[8.1].define(version: 1) do\n  create_table \"stories\", force: :cascade do |t|\n    t.integer \"score\"\n  end\nend\n")
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n")
        .write("app/models/story.rb", "class Story < ApplicationRecord\nend\n")
}

#[test]
fn batches_walk_the_primary_key_whatever_the_scope_orders() {
    app().run_ruby(SCRIPT).assert_passes();
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn batches_walk_the_primary_key_whatever_the_scope_orders_on_spinel() {
    app().run_spinel_with_db(SCRIPT).assert_passes();
}
