//! A paren-less command as a hash value, an array element or one of several arguments does not parse
//! (`{ title: raise "boom" }`), so the emitted Ruby keeps the parentheses the source wrote around it.

use super::emit_and_run;

fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog().edit(
        "app/models/article.rb",
        "class Article < ApplicationRecord\n",
        r#"class Article < ApplicationRecord
  def self.guarded_build
    Article.new(title: (raise "boom"))
  rescue RuntimeError => e
    e.message
  end

  def self.guarded_list
    [1, (raise "list")]
  rescue RuntimeError => e
    e.message
  end
"#,
    )
}

const SCRIPT: &str = r#"got = [Article.guarded_build, Article.guarded_list]
raise "got #{got.inspect}" unless got == ["boom", "list"]
puts "parens kept"
"#;

#[test]
fn a_command_argument_keeps_its_parentheses() {
    let run = app().run_ruby(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("parens kept"), "{}", run.stdout);
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_command_argument_keeps_its_parentheses_on_spinel() {
    let run = app().run_spinel_with_db(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("parens kept"), "{}", run.stdout);
}
