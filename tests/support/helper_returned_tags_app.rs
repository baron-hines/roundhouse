//! A helper that answers a tag builder's markup, shared by `emit_and_run::helper_returned_tags` (ruby) and
//! `spinel_toolchain::helper_returned_tags` (the Spinel lane).

use super::emit_and_run;

pub const TEST: &str = "test/controllers/helper_tags_controller_test.rb";

/// A helper that answers a tag builder's markup (`image_tag`, `content_tag`) hands the view safe HTML, as Rails' do:
/// the view writes it as markup and `link_to` takes it as its body unescaped (lobsters' `avatar_img` inside
/// `inline_avatar_for`, and `content_tag(:a, how_long_ago_label(t))`'s `<time>`). A helper answering a plain String
/// is escaped there, as Rails escapes one.
pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .write(
            "app/helpers/articles_helper.rb",
            "module ArticlesHelper\n  def avatar(size)\n    image_tag(\"/a-#{size}.png\", class: \"avatar\", alt: \"\")\n  end\n\n  def linked_avatar(article)\n    link_to avatar(16), article_path(article), {tabindex: \"-1\"}\n  end\n\n  def stamp(label)\n    content_tag(:time, label, datetime: \"2026-01-01\")\n  end\n\n  def stamp_link(label)\n    content_tag(:a, stamp(label), href: \"/x\")\n  end\n\n  def plain(label)\n    \"<b>#{label}</b>\"\n  end\n\n  def plain_link\n    link_to plain(\"x\"), \"/y\"\n  end\nend\n",
        )
        .edit(
            "app/views/articles/index.html.erb",
            "<%= turbo_stream_from \"articles\" %>\n",
            "<%= turbo_stream_from \"articles\" %>\n<p id=\"img\"><%= avatar(32) %></p>\n<p id=\"link\"><%= linked_avatar(@articles.first) %></p>\n<p id=\"time\"><%= stamp(\"now\") %></p>\n<p id=\"tlink\"><%= stamp_link(\"then\") %></p>\n<p id=\"plain\"><%= plain_link %></p>\n",
        )
        .write(
            "test/controllers/helper_tags_controller_test.rb",
            r#"require "test_helper"

class HelperTagsControllerTest < ActionDispatch::IntegrationTest
  test "a helper's tag is markup" do
    get articles_url
    assert_response :success
    assert_select "p#img img.avatar", 1
    assert_select "p#link a img.avatar", 1
    assert_select "p#time time", "now"
    assert_match %r{<p id="link"><a [^>]*href="/articles/\d+"[^>]*><img [^>]*class="avatar"[^>]*></a></p>}, response.body
    assert_includes response.body, %(<p id="tlink"><a href="/x"><time datetime="2026-01-01">then</time></a></p>)
    assert_includes response.body, %(<p id="plain"><a href="/y">&lt;b&gt;x&lt;/b&gt;</a></p>)
  end
end
"#,
        )
}
