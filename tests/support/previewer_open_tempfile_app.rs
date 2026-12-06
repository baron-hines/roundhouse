//! A previewer subclass whose own method writes through Rails' private `open_tempfile` (campfire's
//! TimeLimitedVideoPreviewer#capture). Shared by `emit_and_run::previewer_open_tempfile` (ruby) and
//! `spinel_toolchain::previewer_open_tempfile`.

use super::emit_and_run;

const PREVIEWER: &str = "class ScratchPreviewer < ActiveStorage::Previewer::VideoPreviewer\n  def roundtrip(text)\n    kept = nil\n    got = open_tempfile do |file|\n      kept = file.path\n      file.write(text)\n      file.rewind\n      file.read\n    end\n    [got, File.exist?(kept)]\n  end\nend\n";

pub const SCRIPT: &str = "got, left = ScratchPreviewer.new.roundtrip(\"frame\")\nraise \"read #{got.inspect}\" unless got == \"frame\"\nraise \"tempfile left behind\" if left\nbegin\n  ScratchPreviewer.new.open_tempfile { |f| f }\n  raise \"open_tempfile is public\"\nrescue NoMethodError\nend\nputs \"previewer open_tempfile passed\"\n";

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog().write("app/models/scratch_previewer.rb", PREVIEWER)
}
