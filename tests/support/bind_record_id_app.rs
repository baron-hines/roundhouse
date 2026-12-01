//! A record given to a `?` placeholder binds as its id, as Rails' `quote_bound_value` reads `id_for_database`
//! (lobsters' `Moderation.for_story` passes `story.user` and `story`), in a list for `IN (?)` too. Shared by
//! `emit_and_run::bind_record_id` (ruby) and `spinel_toolchain::bind_record_id` (the Spinel lane).

use super::emit_and_run;

pub const TEST: &str = "test/models/bind_record_id_test.rb";

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog().write(
        TEST,
        r#"require "test_helper"

class BindRecordIdTest < ActiveSupport::TestCase
  test "a record binds as its id" do
    a = Article.create!(title: "Bound", body: "A body long enough to pass validation.")
    b = Article.create!(title: "Other", body: "A body long enough to pass validation.")
    assert_equal ["Bound"], Article.where("id = ?", a).map(&:title)
    assert_equal ["Bound", "Other"], Article.where("id IN (?)", [a, b]).order(:id).map(&:title)
  end
end
"#,
    )
}
