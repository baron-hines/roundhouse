use super::emit_and_run;

/// A class nested in a module an initializer defines (`SiteSettings::Hosts`) loads with that module at boot, so a read
/// of it from the app is as live as one of the module: it is kept with its root, written nested or compact. An unread
/// root and its classes (which read a constant nothing defines) are still left out.
#[test]
fn an_initializer_modules_nested_class_is_kept_with_it() {
    emit_and_run::real_blog()
        .write(
            "config/initializers/site_settings.rb",
            "module SiteSettings\n  class Hosts\n    def self.primary\n      \"https://example.test\"\n    end\n  end\nend\n\nclass SiteSettings::Mirror\n  def self.host\n    \"https://mirror.test\"\n  end\nend\n",
        )
        .write("config/initializers/unread.rb", "module UnreadSettings\n  class Hosts\n    def self.primary\n      Missing.call\n    end\n  end\nend\n")
        .edit(
            "app/models/article.rb",
            "class Article < ApplicationRecord\n",
            "class Article < ApplicationRecord\n  def self.site_hosts\n    [SiteSettings::Hosts.primary, SiteSettings::Mirror.host]\n  end\n\n",
        )
        .run_ruby(
            r#"got = Article.site_hosts
raise "got: #{got.inspect}" unless got == ["https://example.test", "https://mirror.test"]
puts "PASS"
"#,
        )
        .assert_passes();
}
