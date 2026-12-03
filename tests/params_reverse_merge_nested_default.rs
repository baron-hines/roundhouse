//! `<permit-chain>.reverse_merge(k: default)` for an array or hash key the
//! chain permits (`tags: []`, `extras: {}`). Rails' `reverse_merge` keeps
//! the request's value and takes the default only for a key the request
//! left out, as it does for a scalar key (#2190). Before, the default was
//! assigned unconditionally and the struct never read the request's value
//! for that key.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;

const SCHEMA: &str = r#"ActiveRecord::Schema[8.1].define(version: 1) do
  create_table "widgets", force: :cascade do |t|
    t.string "name"
    t.json "extras"
    t.json "tags"
  end
end
"#;

const PROBE: &str = r##"
def post(body)
  env = { "REQUEST_METHOD" => "POST", "PATH_INFO" => "/widgets", "QUERY_STRING" => "", "CONTENT_TYPE" => "application/json", "CONTENT_LENGTH" => body.bytesize.to_s, "rack.input" => StringIO.new(body) }
  status, _headers, out = Main.run_rack(env)
  text = +""
  out.each { |part| text << part }
  [status, text]
end
got = [post(%({"widget":{"name":"a","extras":{"x":"1"},"tags":["t"]}})), post(%({"widget":{"name":"b"}})), post(%({"widget":{"extras":{"y":"2"}}}))]
want = [
  [200, %({"name":"a","extras":{"x":"1"},"tags":["t"]})],
  [200, %({"name":"b","extras":{"d":"1"},"tags":["d"]})],
  [200, %({"name":"none","extras":{"y":"2"},"tags":["d"]})],
]
raise got.inspect unless got == want
puts "ALL OK"
"##;

fn app(helper: &str) -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n")
        .write("app/models/widget.rb", "class Widget < ApplicationRecord\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::API\nend\n")
        .write(
            "app/controllers/widgets_controller.rb",
            &format!("class WidgetsController < ApplicationController\n  def create\n    widget = Widget.create!(widget_params)\n    render json: {{ name: widget.name, extras: widget.extras, tags: widget.tags }}\n  end\n\n  private\n\n  def widget_params\n    {helper}\n  end\nend\n"),
        )
        .write("config/routes.rb", "Rails.application.routes.draw do\n  resources :widgets, only: %i[create]\nend\n")
}

#[test]
fn a_permitted_array_or_hash_key_keeps_the_requests_value() {
    app(r#"params.require(:widget).permit(:name, extras: {}, tags: []).reverse_merge(name: "none", extras: { "d" => "1" }, tags: ["d"])"#)
        .run_ruby(PROBE)
        .assert_passes();
}

/// The `expect` form names the same keys.
#[test]
fn the_expect_form_keeps_the_requests_value_too() {
    app(r#"params.expect(widget: [:name, extras: {}, tags: []]).reverse_merge(name: "none", extras: { "d" => "1" }, tags: ["d"])"#)
        .run_ruby(PROBE)
        .assert_passes();
}

