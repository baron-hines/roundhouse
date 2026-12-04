//! `record.clone` shares the original's attributes, as Rails' `ActiveRecord::Core#clone` does (a shallow copy that
//! holds the same `@attributes`). lobsters' `SettingsController#update` rolls the session token on
//! `@edit_user = @user.clone` and stores `@user.session_token`; with a copy of its own, the stored token was stale
//! and the user was signed out. Shared by `emit_and_run::record_clone` (ruby) and `spinel_toolchain::record_clone`.

use super::emit_and_run;

pub const SCHEMA: &str = "ActiveRecord::Schema.define do\ncreate_table(:accounts) { |t| t.string :token, null: false; t.string :note }\ncreate_table(:notes) { |t| t.string :body }\nend\n";

pub const ACCOUNT: &str = r#"class Account < ActiveRecord::Base
  def roll_token
    self.token = token + "!"
  end

  def note_from
    self.note = yield
  end

  def copy
    clone
  end

  def self.edited(id)
    account = Account.find(id)
    copy = account.clone
    copy.roll_token
    copy.save
    account.note = "back"
    [account, copy]
  end

  def self.chained(id)
    first = Account.find(id).clone
    second = first.clone
    second.token = "third"
    first
  end
end
"#;

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write("db/schema.rb", SCHEMA)
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write("app/models/account.rb", ACCOUNT)
        .write("app/models/note.rb", "class Note < ActiveRecord::Base\nend\n")
}

pub fn script() -> String {
    r##"a = Account.create(token: "t", note: "n")
pair = Account.edited(a.id)
orig = pair[0]
copy = pair[1]
raise "the original reads the copy's write: #{orig.token.inspect}" unless orig.token == "t!"
raise "the copy reads the original's write: #{copy.note.inspect}" unless copy.note == "back"
raise "a clone is its own object" if orig.equal?(copy)
raise "saved: #{Account.find(a.id).token.inspect}" unless Account.find(a.id).token == "t!"
raise "a clone of a clone shares too" unless Account.chained(a.id).token == "third"
other = Account.create(token: "u", note: "m")
other.roll_token
raise "an unrelated record: #{a.token.inspect}" unless a.token == "t"
copy = a.copy
copy.note_from { "yielded" }
raise "an implicit-self clone shares, through a yielding writer: #{a.note.inspect}" unless a.note == "yielded"
puts "record clone passed"
"##
    .to_string()
}
