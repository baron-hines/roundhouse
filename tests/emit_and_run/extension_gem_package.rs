//! An installed gem with a C extension the app names is carried in the Spinel tree as a spin path package, its
//! `lib/` and `ext/` as installed, and Spinel's C extension layer builds the C: the gem's Ruby and its C answer as
//! under CRuby (`Dicer.roll_twice(21)` is `"42!"` there). A gem whose extension is not C keeps the unknown-gem error.

use roundhouse::project::BuildTarget;

use super::emit_and_run;

const GEM_DIR: &str = "vendor/bundle/ruby/3.4.0/gems/dicer-0.1.0";

fn app(native: &str, source: &str) -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .edit("Gemfile.lock", "    debug (1.11.1)\n", "    dicer (0.1.0)\n    debug (1.11.1)\n")
        .edit("Gemfile.lock", "DEPENDENCIES\n", "DEPENDENCIES\n  dicer\n")
        .write(".bundle/config", "---\nBUNDLE_PATH: \"vendor/bundle\"\n")
        .write(
            &format!("{GEM_DIR}/lib/dicer.rb"),
            "require \"dicer/version\"\nrequire \"dicer_native\"\n\nmodule Dicer\n  def self.roll_twice(n)\n    \"#{Native.twice(n)}!\"\n  end\nend\n",
        )
        .write(&format!("{GEM_DIR}/lib/dicer/version.rb"), "module Dicer\n  VERSION = \"0.1.0\"\nend\n")
        .write(&format!("{GEM_DIR}/ext/dicer_native/extconf.rb"), "require \"mkmf\"\ncreate_makefile(\"dicer_native\")\n")
        .write(&format!("{GEM_DIR}/ext/dicer_native/{native}"), source)
        .write(&format!("{GEM_DIR}/ext/dicer_native/Makefile"), "all:\n")
        .edit(
            "app/models/article.rb",
            "class Article < ApplicationRecord\n",
            "class Article < ApplicationRecord\n  def dice\n    Dicer.roll_twice(title.length)\n  end\n",
        )
        .write(
            "test/models/dicer_test.rb",
            r##"require "test_helper"

class DicerTest < ActiveSupport::TestCase
  test "the gem's C answers through its Ruby" do
    assert_equal "42!", Dicer.roll_twice(21)
    assert_equal 10, Dicer::Native.twice(5)
    assert_equal "0.1.0", Dicer::VERSION
  end
end
"##,
        )
}

const C: &str = r##"#include <ruby.h>

static VALUE twice(VALUE self, VALUE n) {
  return LONG2NUM(NUM2LONG(n) * 2);
}

void Init_dicer_native(void) {
  VALUE mod = rb_define_module("Dicer");
  VALUE native = rb_define_module_under(mod, "Native");
  rb_define_module_function(native, "twice", twice, 1);
}
"##;

#[test]
fn a_c_extension_gem_is_carried_as_a_spin_package() {
    let (tree, errors) = app("dicer_native.c", C).emit(BuildTarget::Spinel);
    assert!(!errors.iter().any(|e| e.contains("unknown gem")), "{errors:#?}");
    let package = tree.join("vendor/cext/dicer");
    for file in ["dicer.rb", "dicer/version.rb", "ext/dicer_native/extconf.rb", "ext/dicer_native/dicer_native.c", "spin.toml"] {
        assert!(package.join(file).is_file(), "missing vendor/cext/dicer/{file}");
    }
    assert!(!package.join("ext/dicer_native/Makefile").exists(), "CRuby's build output is not a source");
    let manifest = std::fs::read_to_string(tree.join("spin.toml")).unwrap();
    assert!(manifest.contains("dicer = { path = \"vendor/cext/dicer\" }"), "{manifest}");
    let model = std::fs::read_to_string(tree.join("app/models/article.rb")).unwrap();
    assert!(model.contains("require \"dicer\""), "{model}");
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_c_extension_gem_runs_on_spinel() {
    app("dicer_native.c", C).run_spin_test("test/dicer_test.rb").assert_passes();
}

#[test]
fn a_cpp_extension_gem_keeps_the_unknown_gem_error() {
    let (tree, errors) = app("dicer_native.cc", C).emit(BuildTarget::Spinel);
    assert!(errors.iter().any(|e| e.contains("constant of an unknown gem") && e.contains("dicer")), "{errors:#?}");
    assert!(!tree.join("vendor/cext/dicer").exists());
}

#[test]
fn a_source_no_extconf_builds_does_not_count_against_the_gem() {
    let (tree, errors) = app("dicer_native.c", C)
        .write(&format!("{GEM_DIR}/ext/dicer_jruby/Helper.cc"), "int helper(void) { return 0; }\n")
        .emit(BuildTarget::Spinel);
    assert!(!errors.iter().any(|e| e.contains("unknown gem")), "{errors:#?}");
    assert!(tree.join("vendor/cext/dicer/ext/dicer_native/dicer_native.c").is_file());
}
