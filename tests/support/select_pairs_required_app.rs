//! `f.select` as Rails' `Tags::Select` renders it: a container of pairs typed as such (a Hash's `to_a`, lobsters'
//! `User::AVATAR_SOURCES.to_a`) gives each option its first as text and last as value, and a `required: true` select
//! of one row with no `prompt:` gets the blank `<option value="" label=" ">` (`placeholder_required?`). Shared by
//! `emit_and_run::select_pairs_required` (ruby) and `spinel_toolchain::select_pairs_required` (the Spinel lane).

use super::emit_and_run;

pub const TEST: &str = "test/controllers/select_probes_controller_test.rb";

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .edit(
            "app/models/article.rb",
            "class Article < ApplicationRecord\n",
            "class Article < ApplicationRecord\n  SOURCES = { Gravatar: \"g\", GitHub: \"h\" }\n",
        )
        .edit(
            "config/routes.rb",
            "  root \"articles#index\"\n",
            "  root \"articles#index\"\n  get \"/select_probe\", to: \"select_probes#show\"\n",
        )
        .write(
            "app/controllers/select_probes_controller.rb",
            "class SelectProbesController < ApplicationController\n  def show\n    @article = Article.new(title: \"h\", body: \"s\")\n  end\nend\n",
        )
        .write(
            "app/views/select_probes/show.html.erb",
            "<%= form_with model: @article, url: \"/select_probe\" do |f| %>\n<p id=\"pairs\"><%= f.select :title, Article::SOURCES.to_a %></p>\n<p id=\"required\"><%= f.select :body, [ [ \"None\", \"n\" ], [ \"Some\", \"s\" ] ], required: true %></p>\n<p id=\"sized\"><%= f.select :body, [ [ \"None\", \"n\" ] ], required: true, size: 3 %></p>\n<% end %>\n",
        )
        .write(
            TEST,
            r#"require "test_helper"

class SelectProbesControllerTest < ActionDispatch::IntegrationTest
  test "select options are Rails'" do
    get "/select_probe"
    assert_response :success
    assert_includes response.body, %(<p id="pairs"><select name="article[title]" id="article_title"><option value="g">Gravatar</option><option selected="selected" value="h">GitHub</option></select></p>)
    assert_includes response.body, %(<p id="required"><select name="article[body]" id="article_body" required="required"><option value="" label=" "></option><option value="n">None</option><option selected="selected" value="s">Some</option></select></p>)
    assert_includes response.body, %(<p id="sized"><select name="article[body]" id="article_body" required="required" size="3"><option value="n">None</option></select></p>)
  end
end
"#,
        )
}
