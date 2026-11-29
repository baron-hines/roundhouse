//! activerecord-typedstore 1.6's `typed_store :col do |s| … end`, read and written as the gem does: a created record
//! stores every declared default but a nil one, a write casts through the declared type and stores the YAML the gem
//! dumps, and a NULL column reads the defaults and saves them. The expected values are the gem's, from Rails 8.1.4.

use super::emit_and_run;

const SCHEMA: &str = r#"ActiveRecord::Schema[8.1].define(version: 1) do
  create_table "users", force: :cascade do |t|
    t.text "settings"
    t.string "name"
  end
end
"#;

const APPLICATION_RECORD: &str = "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n";

const USER: &str = r#"class User < ApplicationRecord
  typed_store :settings do |s|
    s.string :prefers_color_scheme, default: "system"
    s.boolean :email_notifications, default: false
    s.boolean :inbox_mentions, default: true
    s.string :totp_secret
    s.integer :avatar_source
  end
end
"#;

const SCRIPT: &str = r#"def raw(id)
  ActiveRecord::Base.connection.select_value("select settings from users where id = #{id}")
end
got = []
u = User.create!(name: "a")
got << raw(u.id)
got << [u.prefers_color_scheme, u.email_notifications, u.inbox_mentions, u.totp_secret, u.avatar_source]
u.update!(totp_secret: "x", avatar_source: "3", email_notifications: "1")
got << raw(u.id)
v = User.find(u.id)
got << [v.totp_secret, v.avatar_source, v.email_notifications]
ActiveRecord::Base.connection.execute("insert into users (name, settings) values ('old', NULL)")
o = User.find_by(name: "old")
got << [o.prefers_color_scheme, o.inbox_mentions]
o.save!
got << raw(o.id)
u.update!(totp_secret: nil)
got << raw(u.id)
ActiveRecord::Base.connection.execute("insert into users (name, settings) values ('mixed', '---\nextra: 1\navatar_source: 5\nprefers_color_scheme: dark\n')")
m = User.find_by(name: "mixed")
got << [m.avatar_source, m.prefers_color_scheme]
m.update!(email_notifications: true)
got << raw(m.id)
"#;

const WANT: &str = r#"["---\nprefers_color_scheme: system\nemail_notifications: false\ninbox_mentions: true\n", ["system", false, true, nil, nil], "---\nprefers_color_scheme: system\nemail_notifications: true\ninbox_mentions: true\ntotp_secret: x\navatar_source: 3\n", ["x", 3, true], ["system", true], "---\nprefers_color_scheme: system\nemail_notifications: false\ninbox_mentions: true\n", "---\nprefers_color_scheme: system\nemail_notifications: true\ninbox_mentions: true\ntotp_secret:\navatar_source: 3\n", [5, "dark"], "---\nprefers_color_scheme: dark\nemail_notifications: true\ninbox_mentions: true\nextra: 1\navatar_source: 5\n"]"#;

fn app() -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write("app/models/application_record.rb", APPLICATION_RECORD)
        .write("db/schema.rb", SCHEMA)
        .write("app/models/user.rb", USER)
}

#[test]
fn a_typed_store_reads_and_writes_as_the_gem_does() {
    app().run_ruby(&format!("{SCRIPT}raise \"got: #{{got.inspect}}\" unless got.inspect == {WANT:?}\nputs \"typed_store passed\"\n")).assert_passes();
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_typed_store_reads_and_writes_as_the_gem_does_on_spinel() {
    app().run_spinel_with_db(&format!("{SCRIPT}raise \"got: #{{got.inspect}}\" unless got.inspect == {WANT:?}\nputs \"typed_store passed\"\n")).assert_passes();
}
